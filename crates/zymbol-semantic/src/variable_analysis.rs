//! Variable Liveness Analysis for Zymbol-Lang
//!
//! Analyzes variable usage to detect:
//! - Variables declared but never used
//! - Variables that could be optimized away
//! - Dead code related to variable assignments
//! - Invalid access to underscore variables (_variable)

use std::collections::{HashMap, HashSet};
use zymbol_ast::{Block, DestructureItem, DestructurePattern, Expr, ExportItem, Program, Statement};
use zymbol_common::Literal;
use zymbol_span::Span;
use zymbol_error::Diagnostic;

/// Scope identifier
type ScopeId = usize;

/// Scope node in the scope tree
#[derive(Debug, Clone)]
struct ScopeNode {
    parent: Option<ScopeId>,
    /// Underscore variables declared in THIS scope (name -> declaration span,
    /// and whether it is a constant)
    underscore_vars: HashMap<String, (Span, bool)>,
    children: Vec<ScopeId>,
    /// A function's: a `_name` written inside is not the file's.
    function: bool,
}

impl ScopeNode {
    fn new(parent: Option<ScopeId>) -> Self {
        Self {
            parent,
            underscore_vars: HashMap::new(),
            children: Vec::new(),
            function: false,
        }
    }
}

/// Scope tree for tracking block-local _variables
#[derive(Debug)]
struct ScopeTree {
    scopes: Vec<ScopeNode>,
    current: ScopeId,
}

impl ScopeTree {
    fn new() -> Self {
        let root = ScopeNode::new(None);
        Self {
            scopes: vec![root],
            current: 0,
        }
    }

    /// Enter a new scope (create child of current scope)
    fn enter_scope(&mut self) -> ScopeId {
        let new_id = self.scopes.len();
        let parent_id = self.current;

        let new_scope = ScopeNode::new(Some(parent_id));
        self.scopes.push(new_scope);

        // Add as child to parent
        self.scopes[parent_id].children.push(new_id);

        // Make this the current scope
        self.current = new_id;
        new_id
    }

    /// The current scope is a function's, whose writes of a `_name` stay in it.
    fn mark_function(&mut self, function: bool) {
        self.scopes[self.current].function = function;
    }

    /// Exit current scope (return to parent)
    fn exit_scope(&mut self) {
        if let Some(parent_id) = self.scopes[self.current].parent {
            self.current = parent_id;
        }
    }

    /// Declare an underscore variable in current scope
    fn declare_underscore_var(&mut self, name: String, span: Span, is_const: bool) {
        self.scopes[self.current].underscore_vars.insert(name, (span, is_const));
    }

    /// Check if an underscore variable can be accessed from current scope
    /// Returns Ok(()) if valid, Err(Diagnostic) if invalid
    ///
    /// A `write` may be a function's first of a name the file has too, and then
    /// the name is the function's own (`declared_around`).
    fn validate_underscore_access(&self, name: &str, usage_span: &Span, write: bool) -> Result<(), Diagnostic> {
        // Check if this _variable is declared in the CURRENT scope
        if self.scopes[self.current].underscore_vars.contains_key(name) {
            return Ok(()); // Valid - accessing in declaration scope
        }

        // The nearest block around this one that declares it. The FIRST one in the
        // file was asked instead, so a `_x` in an earlier block that had nothing
        // to do with this one turned the rule off for the name (GLB-204).
        if let Some(decl_span) = self.declared_around(name, write) {
            return Err(Diagnostic::error(format!(
                "cannot access underscore variable '{}' from inner scope",
                name
            ))
            .with_span(*usage_span)
            .with_note(format!(
                "'{}' was declared at {}:{}",
                name, decl_span.start.line, decl_span.start.column
            ))
            // One line: a `\n` here printed its second half flush left,
            // after the `= help:` block, where it read as a stray line.
            .with_help(format!(
                "underscore variables are strictly local to their declaration block: \
                 '{}' was declared in an outer scope and cannot be accessed from nested blocks",
                name
            )));
        }

        // Reading from OUTSIDE a name declared in an inner block used to say
        // "cannot access underscore variable '_t' from outer scope", and then
        // the ordinary check said "undefined variable '_t'" as well — one
        // sentence that the name exists and is hidden, one that it does not
        // exist. The second is the true one: a name declared inside a block
        // is never visible outside it, underscore or not, and the same
        // program without the `_` fails the same way. So the underscore
        // was not the cause, and a reader who removed it was still stuck.
        //
        // The one shape that made the name really exist outside — `°_t`,
        // anchored above the loop — is refused by the lexer now, which left
        // this message no case of its own (GLB-039, decided 2026-09-24).

        // Declared nowhere around: a sibling block has its own, and an undefined
        // name is the ordinary check's.
        Ok(())
    }

    /// Whether a write to this _variable is one to a variable that this block,
    /// or one around it, declares.
    fn in_view(&self, name: &str) -> bool {
        self.scopes[self.current].underscore_vars.contains_key(name) || self.declared_around(name, true).is_some()
    }

    /// Where the nearest block around the current one declares this _variable.
    ///
    /// A function is a strong environment (MEM-6): what a `write` in it names is
    /// its own, with or without the `_`, whatever the file calls its variables
    /// (MEM-2, decided 2026-12-29). A read still finds the file's, and is told
    /// that it is out of reach. A constant is the exception, as without the `_`:
    /// it is global (MEM-1), and a write to it is refused.
    fn declared_around(&self, name: &str, write: bool) -> Option<&Span> {
        let mut scope = &self.scopes[self.current];
        let mut left_function = false;
        while let Some(parent) = scope.parent {
            left_function |= scope.function;
            scope = &self.scopes[parent];
            if let Some((span, is_const)) = scope.underscore_vars.get(name) {
                return (*is_const || !(write && left_function)).then_some(span);
            }
        }
        None
    }
}

/// Variable usage information
#[derive(Debug, Clone)]
pub struct VariableInfo {
    /// Name of the variable
    pub name: String,
    /// Span where the variable was declared
    pub declaration_span: Span,
    /// Spans where the variable is read/used
    pub usage_spans: Vec<Span>,
    /// Spans where the variable is assigned (after initial declaration)
    pub assignment_spans: Vec<Span>,
    /// Is this a constant (declared with :=)?
    pub is_const: bool,
    /// Scope depth where this variable was declared
    pub scope_depth: usize,
}

impl VariableInfo {
    fn new(name: String, declaration_span: Span, is_const: bool, scope_depth: usize) -> Self {
        Self {
            name,
            declaration_span,
            usage_spans: Vec::new(),
            assignment_spans: Vec::new(),
            is_const,
            scope_depth,
        }
    }

    /// Check if the variable is ever used (read, not just assigned)
    pub fn is_used(&self) -> bool {
        !self.usage_spans.is_empty()
    }

    /// Check if variable is only declared but never used
    pub fn is_unused(&self) -> bool {
        self.usage_spans.is_empty() && self.assignment_spans.is_empty()
    }

    /// Check if variable is assigned but never read
    pub fn is_write_only(&self) -> bool {
        self.usage_spans.is_empty() && !self.assignment_spans.is_empty()
    }
}

/// Severity level for diagnostics
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Warning,
    Info,
}

/// Variable analysis diagnostic
#[derive(Debug, Clone)]
pub struct VariableDiagnostic {
    pub severity: Severity,
    pub message: String,
    pub span: Span,
    pub help: Option<String>,
}

/// What the file declares, set aside while a function's body is analyzed.
struct Outside {
    variables: HashMap<String, VariableInfo>,
    scope_vars: Vec<HashSet<String>>,
    homes: Vec<usize>,
}

/// Variable liveness analyzer
pub struct VariableAnalyzer {
    /// Current scope depth (0 = global)
    scope_depth: usize,
    /// Variables in current analysis scope
    /// Key: variable name, Value: variable info
    variables: HashMap<String, VariableInfo>,
    /// Declarations a later declaration of the SAME NAME displaced.
    ///
    /// `variables` is keyed by name, so `@ i:1..3 { … }` twice kept only the
    /// second `i` and warned once, about the second site — two unused
    /// iterators, one warning, pointing at one of them. A warning carries a
    /// position, so one for two sites is one of them reported and the other
    /// silently dropped (GLB-003). Displaced entries are kept here and warned
    /// about at the end; usage still marks the CURRENT one, which is right —
    /// a read after a redeclaration reads the new variable.
    retired: Vec<VariableInfo>,
    /// Set of variable names currently in scope (for shadowing detection)
    current_scope_vars: Vec<HashSet<String>>,
    /// The scopes a `°` can anchor a name to, innermost last, as indices of
    /// `current_scope_vars`: the file's, function's or lambda's own, and one for
    /// each loop open in it. A name born of `°` lives in one of these and not in
    /// the block that marks it, so a later write there still reaches it
    /// (GLB-105).
    homes: Vec<usize>,
    /// The hot names a loop declared before its body, and no statement read so
    /// far has written.
    unwritten: HashSet<String>,
    /// The name a `°` brings into being in the statement being read.
    born: Option<String>,
    /// The names read where no variable of the name is in sight. The type
    /// checker reports each as undefined, and the same name is not reported as
    /// unused beside it: `r = r + 1` is one mistake.
    unknown: HashSet<String>,
    /// The file's functions, which a call reads like a name.
    functions: HashSet<String>,
    /// Those the file assigns to as well, which is refused (MEM-7).
    clashes: HashSet<String>,
    /// The names outside the function being analyzed, or `None` in the file's
    /// own code. A function is an environment of its own (MEM-2): its parameters
    /// and variables are other variables than the file's of the same name
    /// (GLB-168).
    outside: Option<Outside>,
    /// Whether the file is a module: its functions write its state (MEM-4),
    /// where a script's functions reach only the constants (MEM-1).
    is_module: bool,
    /// Collected diagnostics
    diagnostics: Vec<VariableDiagnostic>,
    /// Scope tree for tracking block-local _variables
    scope_tree: ScopeTree,
    /// Semantic errors (for _variable violations)
    semantic_errors: Vec<Diagnostic>,
}

impl VariableAnalyzer {
    pub fn new() -> Self {
        Self {
            scope_depth: 0,
            variables: HashMap::new(),
            retired: Vec::new(),
            current_scope_vars: vec![HashSet::new()],
            homes: vec![0],
            unwritten: HashSet::new(),
            born: None,
            unknown: HashSet::new(),
            functions: HashSet::new(),
            clashes: HashSet::new(),
            outside: None,
            is_module: false,
            diagnostics: Vec::new(),
            scope_tree: ScopeTree::new(),
            semantic_errors: Vec::new(),
        }
    }

    /// Get semantic errors collected during analysis
    pub fn semantic_errors(&self) -> &[Diagnostic] {
        &self.semantic_errors
    }

    /// Analyze a program and return diagnostics
    pub fn analyze(&mut self, program: &Program) -> Vec<VariableDiagnostic> {
        self.diagnostics.clear();
        self.variables.clear();
        self.retired.clear();
        self.scope_depth = 0;
        self.current_scope_vars = vec![HashSet::new()];
        self.homes = vec![0];
        self.outside = None;
        self.is_module = program.module_decl.is_some();
        self.scope_tree = ScopeTree::new();
        self.semantic_errors.clear();
        self.unknown.clear();
        self.functions = program.statements.iter().filter_map(|s| match s {
            Statement::FunctionDecl(f) => Some(f.name.clone()),
            _ => None,
        }).collect();
        self.clashes = program.statements.iter().filter_map(|s| match s {
            Statement::Assignment(a) if self.functions.contains(&a.name) => Some(a.name.clone()),
            _ => None,
        }).collect();

        // Analyze all statements in the program
        for statement in &program.statements {
            self.analyze_statement(statement);
        }

        // Constants and variables listed in #> are "used" — mark them before diagnostics
        if let Some(module_decl) = &program.module_decl {
            if let Some(export_block) = &module_decl.export_block {
                for item in &export_block.items {
                    if let ExportItem::Own { name, span, .. } = item {
                        if let Some(var) = self.variables.get_mut(name) {
                            var.usage_spans.push(*span);
                        }
                    }
                }
            }
        }

        // Generate diagnostics for unused variables
        self.generate_diagnostics();

        // Return collected diagnostics
        self.diagnostics.clone()
    }

    /// Enter a new scope
    fn enter_scope(&mut self) {
        self.scope_depth += 1;
        self.current_scope_vars.push(HashSet::new());
        self.scope_tree.enter_scope();
    }

    /// Exit current scope
    fn exit_scope(&mut self) {
        if self.scope_depth > 0 {
            self.current_scope_vars.pop();
            self.scope_depth -= 1;
            self.scope_tree.exit_scope();
        }
    }

    /// Record a variable declaration
    fn declare_variable(&mut self, name: String, span: Span, is_const: bool) {
        // Underscore variables: register in scope tree for strict scoping
        if name.starts_with('_') {
            self.scope_tree.declare_underscore_var(name.clone(), span, is_const);
            // Still track for unused variable warnings (but won't generate them)
            let info = VariableInfo::new(name.clone(), span, is_const, self.scope_depth);
            self.variables.insert(name.clone(), info);
            return;
        }

        // Record the variable, keeping whatever it displaces (see `retired`).
        let info = VariableInfo::new(name.clone(), span, is_const, self.scope_depth);
        if let Some(previous) = self.variables.insert(name.clone(), info) {
            if previous.declaration_span != span {
                self.retired.push(previous);
            }
        }

        // Add to current scope set
        if let Some(scope_set) = self.current_scope_vars.last_mut() {
            scope_set.insert(name);
        }
    }

    /// Record a variable usage (read)
    ///
    /// In the statement that marks a name for the first time — `_x° += i` — the
    /// name is the one being born, and not another of the name around it.
    fn use_variable(&mut self, name: &str, span: Span) {
        // Skip underscore placeholders (but not _variables)
        if name == "_" {
            return;
        }

        // Validate underscore variable access
        if name.starts_with('_') {
            if let Err(diagnostic) = self.scope_tree.validate_underscore_access(name, &span, self.born.as_deref() == Some(name)) {
                self.semantic_errors.push(diagnostic);
                return; // Don't track usage if invalid
            }
        }

        if !self.functions.contains(name)
            && !self.current_scope_vars.iter().any(|scope| scope.contains(name))
            && !self.outside.as_ref().is_some_and(|o| o.variables.contains_key(name))
        {
            self.unknown.insert(name.to_string());
        }

        // A script's function that reads the file's variable is refused by the
        // type checker; the read still counts, so the error comes alone.
        if let Some(info) = self.find_mut(name) {
            info.usage_spans.push(span);
        }
    }

    /// Record a variable assignment (after initial declaration)
    fn assign_variable(&mut self, name: &str, span: Span) {
        // Validate underscore variable access
        if name.starts_with('_') {
            if let Err(diagnostic) = self.scope_tree.validate_underscore_access(name, &span, true) {
                self.semantic_errors.push(diagnostic);
                return; // Don't track assignment if invalid
            }
        }

        if let Some(info) = self.find_mut(name) {
            info.assignment_spans.push(span);
        }
    }

    /// The variable `name` means here: the function's own, or the file's. One
    /// the function had in a block that has ended is not it, if the file has one.
    fn find_mut(&mut self, name: &str) -> Option<&mut VariableInfo> {
        let gone = !self.current_scope_vars.iter().any(|scope| scope.contains(name));
        if let Some(outside) = &mut self.outside {
            if gone && outside.variables.contains_key(name) {
                return outside.variables.get_mut(name);
            }
        }
        self.variables.get_mut(name)
    }

    /// Whether `name` means a constant here.
    fn names_constant(&self, name: &str) -> bool {
        self.variables
            .get(name)
            .or_else(|| self.outside.as_ref()?.variables.get(name))
            .is_some_and(|v| v.is_const)
    }

    /// Whether a write to `name` inside a function reaches what the file
    /// declares: a module's state (MEM-4), or a constant or a module's `_name`,
    /// which are refused elsewhere and are not a new variable of the function.
    fn reaches_outside(&self, name: &str) -> bool {
        let Some(outside) = &self.outside else {
            return false;
        };
        let Some(info) = outside.variables.get(name) else {
            return false;
        };
        (self.is_module || info.is_const)
            && (name.starts_with('_') || outside.scope_vars.iter().any(|scope| scope.contains(name)))
    }

    /// Set the file's names aside: what follows is a function's.
    fn enter_function(&mut self) {
        self.outside = Some(Outside {
            variables: std::mem::take(&mut self.variables),
            scope_vars: std::mem::replace(&mut self.current_scope_vars, vec![HashSet::new()]),
            homes: std::mem::replace(&mut self.homes, vec![0]),
        });
        self.enter_scope();
        // Not in a module: there a write to a plain name is one to its state
        // (MEM-4), so a `_name` of its own beside the module's would be a write
        // that is lost without a word. It stays refused.
        self.scope_tree.mark_function(!self.is_module);
    }

    /// Put the file's names back; the function's are done, and reported at the end.
    fn exit_function(&mut self) {
        self.exit_scope();
        if let Some(outside) = self.outside.take() {
            let own = std::mem::replace(&mut self.variables, outside.variables);
            self.retired.extend(own.into_values());
            self.current_scope_vars = outside.scope_vars;
            self.homes = outside.homes;
        }
    }

    /// Whether a write to `name` reaches a variable that already exists, and so
    /// assigns it rather than declaring a new one: one in view, or one written
    /// hot, which lives above its loop.
    ///
    /// `variables` keeps every name the file ever declared, and the write used
    /// to ask only that: `x` assigned in two sibling blocks — two variables, each
    /// its own scope, `>> x` after either is undefined — came out as one
    /// variable written twice, `assigned but never read` at the first site and
    /// nothing at the second (GLB-105, decided 2026-10-07; the iterator's
    /// version of it was GLB-003, `bind_iterator` below). The scopes of a `_name`
    /// are in the scope tree, and it kept the old rule until GLB-204.
    fn reaches_existing(&self, name: &str) -> bool {
        if !self.variables.contains_key(name) {
            return self.reaches_outside(name);
        }
        self.scope_tree.in_view(name)
            || self.current_scope_vars.iter().any(|scope| scope.contains(name))
    }

    /// Declare a hot name before the loop body that marks it. Not a `_name`: its
    /// scope is the block that writes it, which the scope tree keeps.
    fn announce(&mut self, name: String, at: Span, home: usize) {
        if !name.starts_with('_') && !self.reaches_existing(&name) {
            self.unwritten.insert(name.clone());
            self.declare_hot(name, at, home);
        }
    }

    /// Declare a name in the scope its `°` anchors it to.
    fn declare_hot(&mut self, name: String, at: Span, home: usize) {
        self.declare_variable(name.clone(), at, false);
        if home + 1 < self.current_scope_vars.len() {
            if let Some(here) = self.current_scope_vars.last_mut() {
                here.remove(&name);
            }
            self.current_scope_vars[home].insert(name);
        }
    }

    /// A loop iterator binds the way `m = …` binds a visible name: a name in
    /// view is assigned, and any other is declared inside the loop (MEM-7 —
    /// one name, one thing; ERROR-GOL-017).
    ///
    /// In view, not merely known: `variables` keeps every name the file ever
    /// declared, so two sibling loops over `i` would make the second assign the
    /// first loop's `i`, which is gone — and the two unused iterators, one
    /// warning per site since GLB-003, would come out as one.
    fn bind_iterator(&mut self, name: &str, span: Span) {
        if self.current_scope_vars.iter().any(|scope| scope.contains(name))
            || (!name.starts_with('_') && self.reaches_outside(name))
        {
            self.assign_variable(name, span);
        } else {
            self.declare_variable(name.to_string(), span, false);
        }
    }

    /// Analyze a statement
    fn analyze_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Assignment(assignment) => {
                // The statement a loop announced this name for: what it reads
                // of the name itself — `total = °total + n` — is its first use
                // and not a read of the result.
                let announced = assignment.anchor.is_some() && self.unwritten.remove(&assignment.name);
                // Nor is it a read of another variable of the name, in a block
                // that has ended: `? c { x = 9 }` and then `°x += 1`.
                let first_use = announced
                    || (assignment.anchor.is_some() && !self.reaches_existing(&assignment.name));
                let read_before = self.variables.get(&assignment.name).map(|v| v.usage_spans.len());
                // First analyze the value expression (to track variable usage)
                let unknown = first_use && self.unknown.contains(&assignment.name);
                self.born = first_use.then(|| assignment.name.clone());
                self.analyze_expr(&assignment.value);
                self.born = None;
                if first_use {
                    if !unknown {
                        self.unknown.remove(&assignment.name);
                    }
                    if let (Some(info), Some(n)) = (self.variables.get_mut(&assignment.name), read_before) {
                        info.usage_spans.truncate(n);
                    }
                }

                // Then record the assignment
                if announced {
                    // Declared where the loop starts.
                } else if self.reaches_existing(&assignment.name) {
                    // Reassignment
                    self.assign_variable(&assignment.name, assignment.span);
                } else if assignment.anchor.is_some() && !assignment.name.starts_with('_') {
                    let home = *self.homes.last().expect("the file is a home");
                    self.declare_hot(assignment.name.clone(), assignment.span, home);
                } else {
                    // First assignment - declaration
                    self.declare_variable(
                        assignment.name.clone(),
                        assignment.span,
                        false,
                    );
                }
            }

            Statement::ConstDecl(const_decl) => {
                // Analyze value expression first
                self.analyze_expr(&const_decl.value);

                // A second `C := …` does not displace the first: the type
                // checker refuses that program (D5), so the declaration never
                // takes effect. Recording it retired the first one, and a
                // retired declaration nothing used is reported unused — so
                // `C := 1  C := 2  >> C ¶` warned that C was never used while
                // printing it two lines down.
                if !self.names_constant(&const_decl.name) {
                    self.declare_variable(
                        const_decl.name.clone(),
                        const_decl.span,
                        true,
                    );
                }
            }

            Statement::Output(output) => {
                // Analyze all output expressions
                for expr in &output.exprs {
                    self.analyze_expr(expr);
                }
            }

            Statement::Input(input) => {
                // The prompt is printed before the line is read, so the names it
                // interpolates are read first. It is not an Expr, and skipping it
                // reported a variable used only there as unused (GLB-023).
                if let Some(zymbol_ast::InputPrompt::Interpolated(parts)) = &input.prompt {
                    for part in parts {
                        if let zymbol_lexer::StringPart::Variable(name) = part {
                            self.use_variable(name, input.span);
                        }
                    }
                }
                // Input creates a variable if it doesn't exist
                if !self.reaches_existing(&input.variable) {
                    self.declare_variable(
                        input.variable.clone(),
                        input.span,
                        false,
                    );
                }
            }

            Statement::If(if_stmt) => {
                // Analyze condition
                self.analyze_expr(&if_stmt.condition);

                // Analyze then block
                self.analyze_block(&if_stmt.then_block);

                // Analyze else-if branches
                for else_if in &if_stmt.else_if_branches {
                    self.analyze_expr(&else_if.condition);
                    self.analyze_block(&else_if.block);
                }

                // Analyze else block
                if let Some(else_block) = &if_stmt.else_block {
                    self.analyze_block(else_block);
                }
            }

            Statement::Loop(loop_stmt) => {
                // Analyze loop condition for while loops
                if let Some(condition) = &loop_stmt.condition {
                    self.analyze_expr(condition);
                }

                // Analyze iterable for for-each loops
                if let Some(iterable) = &loop_stmt.iterable {
                    self.analyze_expr(iterable);
                }

                // A name the body marks with `°` is there from the second
                // pass on, so a read written before the mark is a read of it.
                let hot = zymbol_ast::HotNames::of_loop(&loop_stmt.body);
                let mut turned: Vec<String> = loop_stmt.iterator_var.iter().cloned().collect();
                if let Some(pattern) = &loop_stmt.iterator_pattern {
                    turned.extend(pattern.bound_names());
                }
                let above = *self.homes.last().expect("the file is a home");
                for (name, at) in hot.above.into_iter().filter(|(n, _)| !turned.contains(n)) {
                    self.announce(name, at, above);
                }

                // Enter loop body scope first
                self.enter_scope();

                // The iterator binds like `m = …`: a new name is declared
                // inside the loop scope, and a name already visible is
                // ASSIGNED — the block has no namespace of its own (MEM-7), and
                // every engine writes the outer `m`. Declaring it here as well
                // retired the outer variable and reported it unused while the
                // program read it after the loop (ERROR-GOL-017).
                //
                // A constant is neither: the type checker refuses that loop
                // (D5), so the iterator never exists, and declaring it anyway
                // retired the constant and reported it unused while the program
                // read it (GLB-056, step P4.7) — the same reason `ConstDecl`
                // skips a second declaration below.
                if let Some(iterator_var) = &loop_stmt.iterator_var {
                    if !self.names_constant(iterator_var) {
                        self.bind_iterator(iterator_var, loop_stmt.span);
                    }
                }
                // `@ (k, v):pares` binds every name its pattern names, the
                // same way a single iterator name is bound.
                if let Some(pattern) = &loop_stmt.iterator_pattern {
                    for name in pattern.bound_names() {
                        self.bind_iterator(&name, loop_stmt.span);
                    }
                }

                let own = self.current_scope_vars.len() - 1;
                self.homes.push(own);
                for (name, at) in hot.here {
                    self.announce(name, at, own);
                }

                // Analyze loop body statements (don't use analyze_block to avoid double scope entry)
                for statement in &loop_stmt.body.statements {
                    self.analyze_statement(statement);
                }

                // Exit loop body scope
                self.homes.pop();
                self.exit_scope();
            }

            Statement::FunctionDecl(func) => {
                self.enter_function();

                // Function parameters are considered "used" automatically
                for param in &func.parameters {
                    let param_name = param.name.clone();

                    // Declare parameter and mark as used
                    self.declare_variable(
                        param_name.clone(),
                        param.span,
                        false,
                    );
                    // Mark as used immediately (parameters are always "used")
                    self.use_variable(&param_name, param.span);
                }

                // The body is the scope of the parameters, not a block inside it:
                // `f(_x) { <~ _x }` reads its own name.
                for statement in &func.body.statements {
                    self.analyze_statement(statement);
                }

                self.exit_function();
            }

            Statement::Return(ret) => {
                if let Some(value) = &ret.value {
                    self.analyze_expr(value);
                }
            }

            Statement::Match(match_stmt) => {
                // Analyze scrutinee
                self.analyze_expr(&match_stmt.scrutinee);

                // Analyze each case
                for case in &match_stmt.cases {
                    self.analyze_pattern(&case.pattern);

                    // `##Kind(m) =>` is a birth like `m = …`: a name already
                    // visible is assigned (MEM-7 — one name, one thing), and a
                    // new one lives in the arm and no further.
                    let bound = case.pattern.bound_name();
                    if let Some(name) = bound {
                        self.enter_scope();
                        if self.reaches_existing(name) {
                            self.assign_variable(name, case.pattern.span());
                        } else {
                            self.declare_variable(name.to_string(), case.pattern.span(), false);
                        }
                    }

                    if let Some(value) = &case.value {
                        self.analyze_expr(value);
                    }

                    if let Some(block) = &case.block {
                        self.analyze_block(block);
                    }

                    if bound.is_some() {
                        self.exit_scope();
                    }
                }
            }

            Statement::Break(_) | Statement::Continue(_) | Statement::Newline(_) => {
                // No variables involved
            }

            Statement::Expr(expr_stmt) => {
                self.analyze_expr(&expr_stmt.expr);
            }

            Statement::CliArgsCapture(capture) => {
                // CLI args capture creates a variable
                if !self.reaches_existing(&capture.variable_name) {
                    self.declare_variable(
                        capture.variable_name.clone(),
                        capture.span,
                        false,
                    );
                }
            }

            Statement::DestructureAssign(d) => {
                // Analyze RHS first (all variables on RHS are used before LHS bindings)
                self.analyze_expr(&d.value);
                // Declare each bound variable
                let names: Vec<(String, zymbol_span::Span)> = match &d.pattern {
                    DestructurePattern::Array(items) | DestructurePattern::Positional(items) => {
                        items.iter().filter_map(|item| match item {
                            DestructureItem::Bind(name) | DestructureItem::Rest(name) => Some((name.clone(), d.span)),
                            DestructureItem::Ignore => None,
                        }).collect()
                    }
                    DestructurePattern::NamedTuple(pairs) => {
                        pairs.iter().map(|(_, var)| (var.clone(), d.span)).collect()
                    }
                };
                for (name, span) in names {
                    if !self.reaches_existing(&name) {
                        self.declare_variable(name, span, false);
                    } else {
                        self.assign_variable(&name, span);
                    }
                }
            }

            Statement::LifetimeEnd(lifetime_end) => {
                // Lifetime end marks explicit destruction of a variable
                // For now, just mark it as used (Phase 6 will add full semantics)
                self.use_variable(&lifetime_end.variable_name, lifetime_end.span);
            }

            Statement::Try(try_stmt) => {
                // Analyze try block
                self.analyze_block(&try_stmt.try_block);

                // Analyze catch clauses
                for catch in &try_stmt.catch_clauses {
                    // Open ONE scope for the catch body and declare _err inside it,
                    // so _err is at the same scope level as the statements that use it.
                    // (Declaring _err before analyze_block() would put it one level above,
                    // triggering the "cannot access underscore variable from inner scope" error.)
                    self.enter_scope();
                    self.declare_variable("_err".to_string(), catch.span, false);
                    for statement in &catch.block.statements {
                        self.analyze_statement(statement);
                    }
                    self.exit_scope();
                }

                // Analyze finally clause
                if let Some(ref finally) = try_stmt.finally_clause {
                    self.analyze_block(&finally.block);
                }
            }
            Statement::Sleep(s) => self.analyze_expr(&s.duration),

            Statement::ClearScreen(_) => {}

            Statement::KeyInput(ki) => {
                for name in ki.variables() {
                    if !self.reaches_existing(name) {
                        self.declare_variable(name.clone(), ki.span, false);
                    } else {
                        self.assign_variable(name, ki.span);
                    }
                }
            }

            Statement::OutputPos(op) => {
                for expr in op.slots.iter().flatten() { self.analyze_expr(expr); }
                for item in &op.items {
                    self.analyze_expr(item);
                }
            }

            Statement::TuiBlock(tb) => self.analyze_block(&tb.body),

            // No variables introduced or consumed — pure runtime side effect
            Statement::SetNumeralMode { .. } => {}
        }
    }

    /// Analyze a block of statements
    fn analyze_pattern(&mut self, pattern: &zymbol_ast::Pattern) {
        use zymbol_ast::Pattern;
        match pattern {
            Pattern::Literal(_, _) | Pattern::Wildcard(_) => {}
            Pattern::Range(lo, hi, _) => {
                self.analyze_expr(lo);
                self.analyze_expr(hi);
            }
            Pattern::List(patterns, _) => {
                for p in patterns { self.analyze_pattern(p); }
            }
            Pattern::Comparison(_, expr, _) => {
                self.analyze_expr(expr);
            }
            Pattern::Ident(name, span) => {
                self.use_variable(name, *span);
            }
            Pattern::Or(alternatives, _) => {
                for alt in alternatives { self.analyze_pattern(alt); }
            }
            // Binds a name; the arm's scope declares it (see the match arms).
            Pattern::ErrorKind(..) => {}
        }
    }

    fn analyze_block(&mut self, block: &Block) {
        self.enter_scope();

        for statement in &block.statements {
            self.analyze_statement(statement);
        }

        self.exit_scope();
    }

    /// Analyze an expression to find variable usages
    fn analyze_expr(&mut self, expr: &Expr) {
        match expr {
            // Grouping parens are transparent
            Expr::Group(group) => self.analyze_expr(&group.expr),

            Expr::Identifier(ident) => {
                // This is a variable usage
                self.use_variable(&ident.name, ident.span);
            }

            Expr::Binary(binary) => {
                self.analyze_expr(&binary.left);
                self.analyze_expr(&binary.right);
            }

            Expr::Unary(unary) => {
                self.analyze_expr(&unary.operand);
            }

            Expr::FunctionCall(call) => {
                self.analyze_expr(&call.callable);
                for arg in &call.arguments {
                    self.analyze_expr(arg);
                }
            }

            Expr::Lambda(lambda) => {
                self.enter_scope();
                let homes = std::mem::replace(&mut self.homes, vec![self.current_scope_vars.len() - 1]);

                // A parameter shadows an outer name for the body only. Declarations
                // are indexed by name, so lift the outer entry out and put it back
                // afterwards — otherwise a read after the lambda (`f(base, 2)`)
                // lands on the parameter's entry and the outer `base` is reported
                // unused (GLB-074, the shape of GLB-003).
                let shadowed: Vec<(String, Option<VariableInfo>)> = lambda
                    .params
                    .iter()
                    .map(|p| (p.clone(), self.variables.remove(p)))
                    .collect();

                // Lambda parameters are considered used
                for param in &lambda.params {
                    self.declare_variable(param.clone(), lambda.span, false);
                    self.use_variable(param, lambda.span);
                }

                // Analyze lambda body
                match &lambda.body {
                    zymbol_ast::LambdaBody::Expr(expr) => {
                        self.analyze_expr(expr);
                    }
                    // In the scope of the parameters, as a function's body is.
                    zymbol_ast::LambdaBody::Block(block) => {
                        for statement in &block.statements {
                            self.analyze_statement(statement);
                        }
                    }
                }

                for (name, previous) in shadowed {
                    self.variables.remove(&name);
                    if let Some(info) = previous {
                        self.variables.insert(name, info);
                    }
                }

                self.homes = homes;
                self.exit_scope();
            }

            Expr::Match(match_expr) => {
                // Analyze scrutinee
                self.analyze_expr(&match_expr.scrutinee);

                // Analyze each case
                for case in &match_expr.cases {
                    self.analyze_pattern(&case.pattern);

                    // `##Kind(m) =>` is a birth like `m = …`: a name already
                    // visible is assigned (MEM-7 — one name, one thing), and a
                    // new one lives in the arm and no further.
                    let bound = case.pattern.bound_name();
                    if let Some(name) = bound {
                        self.enter_scope();
                        if self.reaches_existing(name) {
                            self.assign_variable(name, case.pattern.span());
                        } else {
                            self.declare_variable(name.to_string(), case.pattern.span(), false);
                        }
                    }

                    if let Some(value) = &case.value {
                        self.analyze_expr(value);
                    }

                    if let Some(block) = &case.block {
                        self.analyze_block(block);
                    }

                    if bound.is_some() {
                        self.exit_scope();
                    }
                }
            }

            Expr::Tuple(tuple) => {
                for element in &tuple.elements {
                    self.analyze_expr(element);
                }
            }

            Expr::NamedTuple(named_tuple) => {
                for (_field_name, value) in &named_tuple.fields {
                    self.analyze_expr(value);
                }
            }

            Expr::ArrayLiteral(array) => {
                for element in &array.elements {
                    self.analyze_expr(element);
                }
            }

            Expr::Index(index) => {
                self.analyze_expr(&index.array);
                self.analyze_expr(&index.index);
            }

            Expr::CollectionSlice(slice) => {
                self.analyze_expr(&slice.collection);
                if let Some(start) = &slice.start {
                    self.analyze_expr(start);
                }
                if let Some(end) = &slice.end {
                    self.analyze_expr(end);
                }
            }

            Expr::MemberAccess(member) => {
                self.analyze_expr(&member.object);
            }

            Expr::Pipe(pipe) => {
                self.analyze_expr(&pipe.left);
                self.analyze_expr(&pipe.callable);
                for arg in &pipe.arguments {
                    match arg {
                        zymbol_ast::PipeArg::Placeholder => {
                            // Placeholder doesn't use variables
                        }
                        zymbol_ast::PipeArg::Expr(expr) => {
                            self.analyze_expr(expr);
                        }
                    }
                }
            }

            // Collection operations
            Expr::CollectionLength(op) => {
                self.analyze_expr(&op.collection);
            }

            Expr::CollectionAppend(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.element);
            }

            Expr::CollectionInsert(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.index);
                self.analyze_expr(&op.element);
            }

            Expr::CollectionRemoveValue(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.value);
            }

            Expr::CollectionRemoveAll(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.value);
            }

            Expr::CollectionRemoveAt(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.index);
            }

            Expr::CollectionRemoveRange(op) => {
                self.analyze_expr(&op.collection);
                if let Some(start) = &op.start {
                    self.analyze_expr(start);
                }
                if let Some(end) = &op.end {
                    self.analyze_expr(end);
                }
            }

            Expr::CollectionContains(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.element);
            }

            Expr::CollectionUpdate(op) => {
                self.analyze_expr(&op.target);
                self.analyze_expr(&op.value);
            }

            Expr::CollectionMap(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.lambda);
            }

            Expr::CollectionFilter(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.lambda);
            }

            Expr::CollectionReduce(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.initial);
                self.analyze_expr(&op.lambda);
            }

            Expr::CollectionSortAsc(op) | Expr::CollectionSortDesc(op) | Expr::CollectionSortCustom(op) => {
                self.analyze_expr(&op.collection);
                if let Some(ref cmp) = op.comparator {
                    self.analyze_expr(cmp);
                }
            }

            Expr::CollectionFindAll(op) => {
                self.analyze_expr(&op.collection);
                self.analyze_expr(&op.value);
            }

            // String operations
            Expr::StringRepeat(op) => {
                self.analyze_expr(&op.string);
                self.analyze_expr(&op.count);
            }

            Expr::StringReplace(op) => {
                self.analyze_expr(&op.string);
                self.analyze_expr(&op.pattern);
                self.analyze_expr(&op.replacement);
                if let Some(count) = &op.count {
                    self.analyze_expr(count);
                }
            }

            Expr::StringSplit(op) => {
                self.analyze_expr(&op.string);
                self.analyze_expr(&op.delimiter);
            }

            Expr::ConcatBuild(op) => {
                self.analyze_expr(&op.base);
                for item in &op.items { self.analyze_expr(item); }
            }

            Expr::NumericCast(op) => self.analyze_expr(&op.expr),

            // Numeric/Type operations
            Expr::NumericEval(op) => {
                self.analyze_expr(&op.expr);
            }

            Expr::TypeMetadata(op) => {
                self.analyze_expr(&op.expr);
            }

            // Base conversions
            Expr::BaseConversion(op) => {
                self.analyze_expr(&op.expr);
            }

            // Format expressions
            Expr::Format(op) => {
                self.analyze_expr(&op.expr);
                if let Some(p) = &op.precision {
                    if let zymbol_ast::Precision::Dynamic(e) = p.precision() {
                        self.analyze_expr(e);
                    }
                }
            }

            // Precision expressions
            Expr::Round(op) => {
                self.analyze_expr(&op.expr);
                if let zymbol_ast::Precision::Dynamic(e) = &op.precision {
                    self.analyze_expr(e);
                }
            }

            Expr::Trunc(op) => {
                self.analyze_expr(&op.expr);
                if let zymbol_ast::Precision::Dynamic(e) = &op.precision {
                    self.analyze_expr(e);
                }
            }

            Expr::Literal(lit) => {
                // Only InterpolatedString can reference variables at runtime.
                // Literal::String is a plain (never-interpolated) string — scanning it
                // for {varname} would produce false positives (e.g. "\{foo\}" stores
                // "{foo}" as a plain string but never resolves 'foo').
                if let Literal::InterpolatedString(s) = &lit.value {
                    for name in crate::interpolation::interpolated_names(s) {
                        self.use_variable(&name, lit.span);
                    }
                }
            }

            Expr::Range(range) => {
                // Range expressions: start..end:step. The bounds are full
                // expressions, so a variable used only as a range bound
                // (e.g. the `total` in `@ i:1..total`) counts as a use.
                self.analyze_expr(&range.start);
                self.analyze_expr(&range.end);
                if let Some(step) = &range.step {
                    self.analyze_expr(step);
                }
            }

            // Execute expressions
            Expr::Execute(_) => {
                // Skip for now - these might have variable interpolation
            }

            Expr::BashExec(bash) => {
                for arg in &bash.args {
                    self.analyze_expr(arg);
                }
            }

            // Error handling expressions
            Expr::ErrorCheck(check) => {
                self.analyze_expr(&check.expr);
            }

            Expr::ErrorConstruct(e) => {
                self.analyze_expr(&e.message);
            }

            Expr::ErrorPropagate(prop) => {
                self.analyze_expr(&prop.expr);
            }

            Expr::DeepIndex(di) => {
                self.analyze_expr(&di.array);
                for step in &di.path.steps {
                    self.analyze_expr(&step.index);
                    if let Some(end) = &step.range_end { self.analyze_expr(end); }
                }
            }
            Expr::FlatExtract(fe) => {
                self.analyze_expr(&fe.array);
                for path in &fe.paths {
                    for step in &path.steps {
                        self.analyze_expr(&step.index);
                        if let Some(end) = &step.range_end { self.analyze_expr(end); }
                    }
                }
            }
            Expr::StructuredExtract(se) => {
                self.analyze_expr(&se.array);
                for group in &se.groups {
                    for path in &group.paths {
                        for step in &path.steps {
                            self.analyze_expr(&step.index);
                            if let Some(end) = &step.range_end { self.analyze_expr(end); }
                        }
                    }
                }
            }

            Expr::TerminalSize(_) => {}
        }
    }

    /// Generate diagnostics for all unused variables
    fn generate_diagnostics(&mut self) {
        let mut vars: Vec<&VariableInfo> =
            self.variables.values().chain(self.retired.iter()).collect();
        // The name breaks the tie, and it has to: `self.variables` is a HashMap,
        // whose iteration order Rust randomizes per process, and `sort_by_key`
        // is stable — so any two variables sharing a position kept that random
        // order and the warnings came out shuffled between runs of the SAME
        // file. Positions collide whenever one statement declares several
        // names: `(a, b, c) = t9` gives all three the span of the statement.
        //
        // Nothing in the corpus goldens captures a warning order, so this was
        // invisible there; it surfaced in the formatter's P3 property, which
        // compares `2>&1` and was intermittently blaming `fmt` for a shuffle it
        // had not caused.
        vars.sort_by(|a, b| {
            (a.declaration_span.start.line, a.declaration_span.start.column, &a.name)
                .cmp(&(b.declaration_span.start.line, b.declaration_span.start.column, &b.name))
        });
        for var_info in vars {
            // The name of a function too: the type checker refuses it, and that
            // is the one mistake there is.
            if self.clashes.contains(&var_info.name)
                && self.variables.get(&var_info.name).is_some_and(|v| std::ptr::eq(v, var_info)) {
                continue;
            }

            // Skip underscore-prefixed variables (intentionally unused)
            if var_info.name.starts_with('_') {
                continue;
            }

            // A constant nobody reads is named as what it is (GLB-061, decided
            // 2026-09-25). An assignment to it is refused by the type checker,
            // so "assigned but never read" does not apply either.
            if var_info.is_const && (var_info.is_unused() || var_info.is_write_only()) {
                self.diagnostics.push(VariableDiagnostic {
                    severity: Severity::Warning,
                    message: format!("unused constant '{}'", var_info.name),
                    span: var_info.declaration_span,
                    help: Some("consider removing this constant".to_string()),
                });
            } else if self.unknown.contains(&var_info.name) {
                // Undefined where it is read, which is said already.
            } else if var_info.is_unused() {
                self.diagnostics.push(VariableDiagnostic {
                    severity: Severity::Warning,
                    message: format!("unused variable '{}'", var_info.name),
                    span: var_info.declaration_span,
                    help: Some(
                        "consider removing this variable or prefixing with '_' if intentionally unused".to_string()
                    ),
                });
            } else if var_info.is_write_only() {
                self.diagnostics.push(VariableDiagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "variable '{}' is assigned but never read",
                        var_info.name
                    ),
                    span: var_info.declaration_span,
                    help: Some(
                        "consider removing this variable or using its value".to_string()
                    ),
                });
            }
        }
    }
}

impl Default for VariableAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
