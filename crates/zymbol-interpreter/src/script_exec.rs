//! Script execution evaluation for Zymbol-Lang
//!
//! Handles runtime execution of scripts:
//! - Execute expressions: </ file.zy /> (runs Zymbol scripts, captures output)
//! - Bash exec expressions: <\ expr1 expr2 ... \> (runs shell commands — expressions concatenated)

use std::io::Write;
use std::path::{Path, PathBuf};
use zymbol_ast::{BashExecExpr, ExecuteExpr, Expr};
use zymbol_common::Literal;
use zymbol_lexer::Lexer;
use zymbol_parser::Parser;
use zymbol_span::{FileId, Position, Span};

use crate::{Interpreter, Result, RuntimeError, Value};

impl<W: Write> Interpreter<W> {
    /// Evaluate execute expression: </ file.zy />
    /// Executes a .zy file and captures its output
    pub(crate) fn eval_execute(&mut self, execute: &ExecuteExpr) -> Result<Value> {
        // Resolve the file path relative to the calling script's directory.
        // Absolute paths are used as-is; everything else is resolved from the
        // parent of the current file (or base_dir if there is no current file).
        // `is_absolute` rather than a leading `/`: on Windows `D:\lib\x.zy` is
        // absolute and has no leading slash, so testing for one filed it as relative
        // and joined it onto the current file's directory, producing nonsense.
        let file_path = if Path::new(&execute.path).is_absolute() {
            PathBuf::from(&execute.path)
        } else {
            // The file the `</` is written in: inside a module's function that
            // is the module, not the program that called it (GLB-017 I,
            // decided 2026-09-26).
            let current_dir = self.current_module_path
                .as_ref()
                .or(self.current_file.as_ref())
                .and_then(|p| p.parent())
                .unwrap_or(&self.base_dir);
            current_dir.join(&execute.path)
        };

        // Check if file exists
        // An `##IO`, declared: a file that is not there, and the path's words
        // chose the family — `</ index_type.zy />` was an `##Index` (GLB-099).
        if !file_path.exists() {
            return Err(RuntimeError::kinded(
                "IO",
                format!("file not found: {}", file_path.display()),
                execute.span,
            ));
        }

        // GLB-017 I, decided 2026-09-26: the subscript runs in this process,
        // down the same road `zymbol run` takes — analysed, run by the engine
        // that runs the caller, and a failure carries what the CLI would have
        // written, without the warnings.
        if let Some(runner) = self.subscript_runner.clone() {
            // A status the subscript GIVES (`<~ 3`) is a soft ##IO error, and a
            // subscript that fails is still raised (D2 and D8, 2026-09-30):
            // reporting a failure and crashing are two things, and GLB-017 I
            // decided the second.
            return match runner(&file_path, &execute.args) {
                Ok((printed, 0)) => Ok(Value::String(printed.into())),
                Ok((printed, code)) => Ok(Value::error(crate::ErrorValue::new(
                    "IO",
                    zymbol_common::shell::exit_failure_message(Some(code), &printed),
                ))),
                Err(failure) => Err(RuntimeError::Generic { message: failure, span: execute.span }),
            };
        }

        // Read the file
        let source = std::fs::read_to_string(&file_path)
            .map_err(RuntimeError::Io)?;

        // Parse the file
        let lexer = Lexer::new(&source, FileId(0));
        let (tokens, lex_diagnostics) = lexer.tokenize();

        if !lex_diagnostics.is_empty() {
            // The same sentence `load_module` gives, with the same detail: one
            // engine had two spellings for one failure — `1 lexer errors in
            // ./sub/lexico.zy` here and `1 lexer error(s) in 'm/lexico.zy'`
            // plus the offending line there — and neither told the reader WHERE
            // in the file. Running a script and importing a module are two
            // doors into the same lexer.
            let detail: Vec<String> = lex_diagnostics.iter().map(|d| {
                let loc = d.span
                    .map(|sp| format!("{}:{}:{}", file_path.display(), sp.start.line, sp.start.column))
                    .unwrap_or_else(|| file_path.display().to_string());
                let mut msg = format!("  {}: {}", loc, d.message);
                if let Some(help) = &d.help {
                    msg.push_str(&format!("\n    help: {}", help));
                }
                msg
            }).collect();
            return Err(RuntimeError::Generic {
                message: format!(
                    "{} lexer error(s) in '{}'\n{}",
                    lex_diagnostics.len(),
                    file_path.display(),
                    detail.join("\n")
                ),
                span: execute.span,
            });
        }

        let parser = Parser::new(tokens);
        let program = parser.parse().map_err(|errors| {
            RuntimeError::Generic {
                message: format!("{} parser errors in {}", errors.len(), file_path.display()),
                span: execute.span,
            }
        })?;

        // Create a new interpreter with a buffer to capture output
        let mut buffer = Vec::new();
        let mut script_interp = Interpreter::with_output(&mut buffer);

        // Set the current file for the sub-interpreter
        script_interp.set_current_file(&file_path);

        // The subscript's own arguments (D10), else the caller's.
        if !execute.args.is_empty() {
            script_interp.set_cli_args(execute.args.clone());
        } else if let Some(ref cli_args) = self.cli_args {
            // Convert Value array to String array for set_cli_args
            let args_strings: Vec<String> = cli_args.iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.to_string()),
                    _ => None,
                })
                .collect();
            script_interp.set_cli_args(args_strings);
        }

        // Execute the program. A failure is reported the way the CLI reports
        // it — the message, then where — which is exactly the text the VM passes
        // on, since the VM runs the subscript as a process and its message is
        // that process's stderr. This engine used to print Rust's `Debug` of the
        // error instead: `Located { message: "division by zero", file: …,
        // line: 1, column: 0 }` (GLB-017 B).
        script_interp.execute(&program)
            .map_err(|e| {
                let mut message = format!("Runtime error: {}", e);
                if let Some((file, line)) = e.location() {
                    message.push_str(&format!("\n  --> {}:{}", file, line));
                }
                RuntimeError::Generic { message, span: execute.span }
            })?;

        // Convert captured output to string
        let output_str = String::from_utf8_lossy(&buffer).to_string();

        Ok(Value::String(output_str.into()))
    }

    /// Evaluate bash execute expression: <\ command \>
    /// Executes a bash command and captures its output.
    /// Each arg is evaluated as a Zymbol expression; results are concatenated to form the command.
    /// No implicit separator — use char/string literals for spacing: <\ "ls" ' ' dir \>
    pub(crate) fn eval_bash_exec(&mut self, bash: &BashExecExpr) -> Result<Value> {
        // The text written in the command is the command; every value placed in it
        // is data — one quoted shell word, one per element for a collection (G2,
        // decided by the author on 2026-10-21). A value used to be pasted in as it
        // was: `"x; echo INYECTADO"` ran a second command.
        let mut command = String::new();
        for arg in &bash.args {
            if let Expr::Literal(lit) = arg {
                match &lit.value {
                    Literal::String(s) => {
                        command.push_str(&s.replace('\x01', "{").replace('\x02', "}"));
                        continue;
                    }
                    // A character written in the command is written text too:
                    // `<\ cmd ' ' "hola" \>` puts a space there, not a quoted one.
                    Literal::Char(c) => {
                        command.push(*c);
                        continue;
                    }
                    Literal::InterpolatedString(s) => {
                        for piece in self.interpolation_pieces(s, &lit.span)? {
                            match piece {
                                crate::literals::Piece::Text(t) => {
                                    command.push_str(&t.replace('\x01', "{").replace('\x02', "}"))
                                }
                                crate::literals::Piece::Value(v) => {
                                    if let Err(refused) = Self::push_bash_words(&mut command, &v)? {
                                        return Ok(refused);
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            let value = self.eval_expr(arg)?;
            if let Err(refused) = Self::push_bash_words(&mut command, &value)? {
                return Ok(refused);
            }
        }

        // Execute the shell command — see zymbol_common::shell for which shell that
        // is and why the answer is not obvious on Windows.
        let mut shell = zymbol_common::shell::shell_command(&command).map_err(|e| {
            RuntimeError::Generic {
                message: e.to_string(),
                span: bash.span,
            }
        })?;
        let output = zymbol_common::shell::run_command(&mut shell).map_err(|e| RuntimeError::Generic {
            message: format!(
                "failed to run `{}`: {}",
                shell.get_program().to_string_lossy(),
                e
            ),
            span: bash.span,
        })?;

        // A status other than 0 is a soft ##IO error that carries it (GAP-GOL-011,
        // D2): a failed command and one that printed nothing used to be the same
        // empty string, and nothing could tell them apart.
        if !output.status.success() {
            let said = zymbol_common::shell::failure_text(&output);
            return Ok(Value::error(crate::ErrorValue::new(
                "IO",
                zymbol_common::shell::exit_failure_message(output.status.code(), &said),
            )));
        }

        // Capture both stdout and stderr
        let mut result = String::from_utf8_lossy(&output.stdout).to_string();

        if !output.stderr.is_empty() {
            let stderr_str = String::from_utf8_lossy(&output.stderr);
            if !result.is_empty() {
                result.push_str(&stderr_str);
            } else {
                result = stderr_str.to_string();
            }
        }

        // Strip trailing newline (consistent with shell command substitution $(...) behavior)
        let result = result.trim_end_matches('\n').to_string();

        Ok(Value::String(result.into()))
    }

    /// A value placed in a command: its words, each quoted, joined by a space. A
    /// value the shell cannot take as one word (`cmd.exe` and a `%`) is a soft
    /// `##IO` instead, and the command does not run.
    fn push_bash_words(command: &mut String, value: &Value) -> Result<std::result::Result<(), Value>> {
        let mut words = Vec::new();
        Self::bash_words(value, &mut words)?;
        let mut quoted = Vec::with_capacity(words.len());
        for w in &words {
            match zymbol_common::shell::quote_word(w) {
                Ok(q) => quoted.push(q),
                Err(msg) => return Ok(Err(Value::error(crate::ErrorValue::new("IO", msg)))),
            }
        }
        command.push_str(&quoted.join(" "));
        Ok(Ok(()))
    }

    /// The words of a value: one for a scalar, one per element of a collection, at
    /// any depth — not its display, whose `(`, `[` and `#` the shell would read as
    /// syntax or as a comment.
    fn bash_words(value: &Value, out: &mut Vec<String>) -> Result<()> {
        match value {
            Value::Array(items) | Value::Tuple(items) => {
                for v in items.iter() {
                    Self::bash_words(v, out)?;
                }
            }
            Value::NamedTuple(fields) => {
                for (_, v) in fields.iter() {
                    Self::bash_words(v, out)?;
                }
            }
            other => out.push(Self::value_to_bash_str(other)?),
        }
        Ok(())
    }

    fn value_to_bash_str(value: &Value) -> Result<String> {
        match value {
            Value::String(s) => Ok(s.to_string()),
            Value::Int(n) => Ok(n.to_string()),
            Value::Float(f) => Ok(zymbol_common::num::float_text(*f)),
            Value::Bool(b) => Ok(if *b { "#1" } else { "#0" }.to_string()),
            Value::Char(c) => Ok(c.to_string()),
            Value::Array(arr) => {
                // Join array elements with spaces
                let elements: Vec<String> = arr.iter()
                    .map(Self::value_to_bash_str)
                    .collect::<Result<Vec<_>>>()?;
                Ok(elements.join(" "))
            }
            Value::Tuple(elements) => {
                // Join tuple elements with spaces
                let strs: Vec<String> = elements.iter()
                    .map(Self::value_to_bash_str)
                    .collect::<Result<Vec<_>>>()?;
                Ok(strs.join(" "))
            }
            Value::NamedTuple(fields) => {
                // Join named tuple values with spaces
                let strs: Vec<String> = fields.iter()
                    .map(|(_, v)| Self::value_to_bash_str(v))
                    .collect::<Result<Vec<_>>>()?;
                Ok(strs.join(" "))
            }
            Value::Function(_) => {
                // Create a dummy span for error reporting
                let dummy_span = Span::new(
                    Position { line: 0, column: 0, byte_offset: 0 },
                    Position { line: 0, column: 0, byte_offset: 0 },
                    FileId(0)
                );
                Err(RuntimeError::Generic {
                    message: "cannot use function in bash command interpolation".to_string(),
                    span: dummy_span,
                })
            }
            Value::Error(err) => {
                // Return error representation
                Ok(format!("##{}({})", err.error_type, err.message))
            }
            Value::Unit => Ok(String::new()),
        }
    }
}
