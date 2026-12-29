//! Function and lambda evaluation for Zymbol-Lang
//!
//! Handles runtime evaluation of:
//! - Lambda expressions: x -> expr or (x, y) -> { block }
//! - Lambda calls: Closure execution with captured environment
//! - Function calls: Traditional functions, module functions
//! - Parameter types: Normal, Mutable (~), Output (<~)

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use zymbol_ast::{Expr, ParameterKind};
use zymbol_span::Span;
use crate::{ControlFlow, FunctionDef, FunctionValue, Interpreter, Result, RuntimeError, Value};
use std::io::Write;

impl<W: Write> Interpreter<W> {
    /// Evaluate lambda expression: creates a closure.
    /// Only captures variables that are actually referenced in the lambda body.
    pub(crate) fn eval_lambda(&mut self, lambda: &zymbol_ast::LambdaExpr) -> Result<Value> {
        let mut refs = HashSet::new();
        let excluded: HashSet<&str> = lambda.params.iter().map(|s| s.as_str()).collect();
        collect_refs_in_body(&lambda.body, &excluded, &mut refs);

        let captures = self.capture_only(&refs);

        Ok(Value::function(FunctionValue {
            params: lambda.params.clone(),
            body: lambda.body.clone(),
            captures: Rc::new(captures),
            is_named_fn: false,
            // This evaluation is what the value IS: two names for it agree
            // because assignment clones, and evaluating the expression again —
            // next time round a loop, say — makes a different closure, which is
            // what it is (BUG-ZYB-012).
            identity: crate::FnIdentity::Lambda(crate::next_lambda_identity()),
            // BUG-ZYB-001: a lambda carries the aliases of the scope it was
            // written in, exactly as a named function does. Leaving this empty
            // made the lambda borrow whatever aliases the *call site* happened
            // to have, which is only the same map while it is called from home.
            // `Rc` clone, so a lambda built in a loop costs a refcount bump.
            //
            // Freezing the set here is safe because `<#` must precede every
            // statement in a file (and in a module body) — the parser rejects
            // an import written after one. So by the time any lambda is
            // evaluated, every alias the file will ever have is already in.
            module_aliases: self.import_aliases.clone(),
            functions: Rc::clone(&self.functions),
        }))
    }

    /// Capture only the variables in `names` from the current scope stack.
    fn capture_only(&self, names: &HashSet<String>) -> HashMap<String, Value> {
        if names.is_empty() {
            return HashMap::new();
        }
        let mut captures = HashMap::with_capacity(names.len());
        // Walk from inner to outer scope so inner bindings shadow outer ones
        for scope in self.scope_stack.iter().rev() {
            for name in names {
                if !captures.contains_key(name) {
                    if let Some(val) = scope.get(name) {
                        captures.insert(name.clone(), val.clone());
                    }
                }
            }
        }
        captures
    }

    /// Count a call in, or refuse it: at most `MAX_ACTIVE_CALLS` at once, the
    /// same number in the three engines (D7, GLB-133). The stack check is the
    /// backstop for a path that recurses in Rust without passing a call.
    fn enter_call(&mut self, span: &Span) -> Result<()> {
        use zymbol_common::depth;
        if self.active_calls >= depth::MAX_ACTIVE_CALLS || depth::stack_nearly_spent() {
            return Err(RuntimeError::Generic { message: depth::exceeded_message(), span: *span });
        }
        // A `##Memory` the allocator left pending (D-35): a lambda of one
        // expression called by `$>` runs no statement, so the call checks too.
        if zymbol_common::memory::pending() {
            if let Some(message) = zymbol_common::memory::take_pending() {
                return Err(RuntimeError::Generic { message, span: *span });
            }
        }
        self.active_calls += 1;
        Ok(())
    }

    /// Call a lambda function with given arguments
    pub(crate) fn eval_lambda_call(
        &mut self,
        func: Box<FunctionValue>,
        arg_values: Vec<Value>,
        span: &Span,
    ) -> Result<Value> {
        self.enter_call(span)?;
        let result = self.eval_lambda_call_body(func, arg_values, span);
        self.active_calls -= 1;
        result
    }

    fn eval_lambda_call_body(
        &mut self,
        func: Box<FunctionValue>,
        mut arg_values: Vec<Value>,
        span: &Span,
    ) -> Result<Value> {
        // Validate argument count
        if arg_values.len() != func.params.len() {
            return Err(RuntimeError::Generic {
                message: format!(
                    "lambda expects {} arguments, got {}",
                    func.params.len(),
                    arg_values.len()
                ),
                span: *span,
            });
        }

        // A named function runs as a direct call to it does.
        if let crate::FnIdentity::Named(def) = &func.identity {
            return self.run_function(Rc::clone(def), &[], arg_values, Vec::new(), None, None, Some(&func));
        }

        // HOF fast path: expression lambda with no captures.
        // Expression bodies cannot contain assignment statements, so they cannot
        // write to any outer scope. A simple push_scope/pop_scope is sufficient —
        // no need to hide the caller's scope with the expensive take_call_state cycle.
        if func.captures.is_empty() {
            if let zymbol_ast::LambdaBody::Expr(ref expr) = func.body {
                self.push_scope();
                for (i, param) in func.params.iter().enumerate() {
                    let value = std::mem::replace(&mut arg_values[i], Value::Unit);
                    self.set_variable_new(param, value);
                }
                // This path deliberately skips take_call_state, so it must swap
                // the aliases itself — a lambda called from inside another
                // module sees that module's aliases otherwise (BUG-ZYB-001).
                // `ptr_eq` is the common case: same map, nothing to swap.
                let swap = !Rc::ptr_eq(&self.import_aliases, &func.module_aliases);
                let saved_aliases = if swap {
                    Some(std::mem::replace(&mut self.import_aliases, func.module_aliases.clone()))
                } else {
                    None
                };
                // Pop the scope on the error path too, or the lambda's params
                // leak into the caller's scope view (L16 family).
                let caller_functions = self.enter_file_of(&func);
                let call_line = self.cur_stmt_line;
                let mut result = self.eval_expr(expr);
                // A `$!!` in the body raised an early return. This path skips
                // take_call_state, so nothing else clears it, and the pending
                // Return used to travel out with the value — harmless while the
                // top level ignored a stray Return, and not harmless once a
                // top-level Return became the program's exit status
                // (GAP-ZYB-006): `h = (x -> x$!!)` ended the program mid-file.
                // A `<~` in a `??` arm of the body unwinds out of it: the
                // lambda returns that value (GLB-107).
                if let ControlFlow::Return(value) = &self.control_flow {
                    if result.is_ok() || matches!(result, Err(RuntimeError::Unwind)) {
                        result = Ok(value.clone().unwrap_or(Value::Unit));
                    }
                    self.clear_control_flow();
                }
                if let Some(saved) = saved_aliases {
                    self.import_aliases = saved;
                }
                if let Some(table) = caller_functions {
                    self.functions = table;
                }
                self.pop_scope();
                // Returned: the line is the caller's again (GLB-106).
                if result.is_ok() {
                    self.cur_stmt_line = call_line;
                }
                return result;
            }
        }

        // B2: zero-copy save + fresh isolated scope (see take_call_state)
        let saved = self.take_call_state();

        // G7 fix: functions carry module_aliases captured at definition time.
        // take_call_state() clears import_aliases; restore from the function's own
        // snapshot so that alias::fn calls work regardless of call depth.
        //
        // BUG-ZYB-001: this used to be gated on `is_named_fn`, which left every
        // lambda reading the *caller's* aliases. A lambda that names a module
        // then worked at home and failed the moment it was handed to a function
        // in another module — the natural workaround for GAP-ZYB-005, so the
        // workaround for a gap landed inside a bug.
        if !func.module_aliases.is_empty() {
            self.import_aliases = func.module_aliases.clone();
        }

        // Restore closure captures into the fresh scope (before binding params,
        // so params shadow captures with the same name).
        // Borrow the Rc — clone individual values (O(1) when captures is empty).
        for (name, value) in func.captures.as_ref() {
            self.set_variable(name, value.clone());
        }

        // QW8: move values out of arg_values instead of cloning
        for (i, param) in func.params.iter().enumerate() {
            let value = std::mem::replace(&mut arg_values[i], Value::Unit);
            self.set_variable(param, value);
        }

        // QW1: execute_block_no_scope avoids the extra push_scope/pop_scope that
        // execute_block would add — take_call_state already created scope[0].
        // L16 fix: compute the result WITHOUT early `?` returns — the caller's
        // scope_stack was swapped out by take_call_state, so every exit path
        // (including errors) must run restore_call_state or the caller's
        // variables vanish after a caught error.
        let caller_functions = self.enter_file_of(&func);
        let call_line = self.cur_stmt_line;
        let result: Result<Value> = match &func.body {
            // A `<~` in a `??` arm of the body unwinds out of it, and the
            // lambda returns that value (GLB-107).
            zymbol_ast::LambdaBody::Expr(expr) => match self.eval_expr(expr) {
                Err(RuntimeError::Unwind) => match std::mem::replace(&mut self.control_flow, ControlFlow::None) {
                    ControlFlow::Return(val) => {
                        self.has_control_flow = false;
                        Ok(val.unwrap_or(Value::Unit))
                    }
                    other => {
                        self.control_flow = other;
                        Err(RuntimeError::Unwind)
                    }
                },
                other => other,
            },
            zymbol_ast::LambdaBody::Block(block) => match self.execute_block_no_scope(block) {
                Err(e) => Err(e),
                Ok(()) => match std::mem::replace(&mut self.control_flow, ControlFlow::None) {
                    ControlFlow::Return(val) => {
                        self.has_control_flow = false;
                        Ok(val.unwrap_or(Value::Unit))
                    }
                    // A body that ends without `<~` gives `##_`, named or not
                    // (ZYTW-015): a block lambda called for its effect is a
                    // callback, and the VM and zyjs never refused one.
                    _ => Ok(Value::Unit),
                },
            },
        };

        self.restore_call_state(saved);
        if let Some(table) = caller_functions {
            self.functions = table;
        }
        // Returned: the line is the caller's again (GLB-106).
        if result.is_ok() {
            self.cur_stmt_line = call_line;
        }
        result
    }

    /// Puts in view the functions of the file `func` was written in, and gives
    /// back the caller's when they were others.
    #[inline]
    fn enter_file_of(&mut self, func: &FunctionValue) -> Option<crate::FunctionTable> {
        (!Rc::ptr_eq(&self.functions, &func.functions))
            .then(|| std::mem::replace(&mut self.functions, Rc::clone(&func.functions)))
    }

    /// Evaluate a function call
    pub(crate) fn eval_function_call(&mut self, call: &zymbol_ast::FunctionCallExpr) -> Result<Value> {
        // Determine what we're calling based on the callable expression
        match call.callable.unwrap_group() {
            // Simple identifier: could be lambda variable or traditional function
            Expr::Identifier(ident) => {
                // Check if it's a lambda stored in a variable
                if let Some(Value::Function(func)) = self.get_variable(&ident.name).cloned() {
                    let mut arg_values = Vec::with_capacity(call.arguments.len());
                    for arg in &call.arguments {
                        arg_values.push(self.eval_expr(arg)?);
                    }
                    return self.eval_lambda_call(func, arg_values, &call.span);
                }

                // A name of the running function hides the file's function
                // (MEM-2), whatever it holds (GLB-192).
                if self.get_variable(&ident.name).is_some() {
                    return Err(RuntimeError::kinded(
                        "Type",
                        format!("'{}' is not a function", ident.name),
                        call.span,
                    ));
                }

                // A lambda variable ended with `\` is not a missing function:
                // say what happened, as the VM and zyjs do (ZYTW-007, step P4.7).
                if !self.functions.borrow().contains_key(&ident.name) {
                    self.check_variable_alive(&ident.name, &call.span)?;
                }

                // Not a lambda variable - look up as traditional function
                let func_def = self.functions.borrow().get(&ident.name).cloned().ok_or_else(|| {
                    // The analyzer refuses a name nothing defines, so inside a
                    // function this one is a variable of the file that holds
                    // something else — `file_vars` keeps only what can be called.
                    if self.call_depth > 0 {
                        return RuntimeError::kinded(
                            "Type",
                            format!("'{}' is not a function", ident.name),
                            call.span,
                        );
                    }
                    RuntimeError::Generic {
                        message: format!("undefined function: '{}'", ident.name),
                        span: call.span,
                    }
                })?;

                self.eval_traditional_function_call(func_def, &call.arguments, &call.span, None, Some(&ident.name))
            }

            // Member access: a module's function when the object is an import
            // alias; otherwise the dot reads a value — a dictionary key — which
            // is then called, as in the VM and zyjs (step P4-3). Every `x.f(…)`
            // used to be taken for a module call: `d.f(1)` on a dictionary
            // holding a lambda said "undefined module alias: 'd'", and `.f(2)`
            // on an Int said "member function calls not supported".
            Expr::MemberAccess(member) => {
                // A variable of the running function with the alias's name hides it
                // behind a `.`, never behind `::` (GLB-070, decided 2026-09-26).
                let is_module = matches!(member.object.unwrap_group(),
                    Expr::Identifier(id) if self.import_aliases.contains_key(&id.name)
                        && (member.is_module_access || !self.variable_hides_alias(&id.name)));
                if !is_module {
                    return self.call_evaluated(call);
                }
                if let Expr::Identifier(module_ident) = member.object.unwrap_group() {
                    let module_alias = &module_ident.name;
                    let func_name = &member.field;

                    let module_path = self.import_aliases.get(module_alias).ok_or_else(|| {
                        RuntimeError::Generic {
                            message: format!("undefined module alias: '{}'", module_alias),
                            span: call.span,
                        }
                    })?;

                    let module = self.loaded_modules.get(module_path).ok_or_else(|| {
                        RuntimeError::Generic {
                            message: format!("module '{}' not loaded", module_alias),
                            span: call.span,
                        }
                    })?;

                    // A Generic, so it is located (`--> file:line`) and caught
                    // with the sentence it prints — the VM's and zyjs's. The
                    // dedicated variant printed one sentence and put another,
                    // `function 'f' not exported from module 'm'`, into `_err`
                    // (step P4.7).
                    let func_def = module.functions.get(func_name).cloned().ok_or_else(|| {
                        RuntimeError::Generic {
                            message: format!("module '{}' does not export function '{}'",
                                             module_alias, func_name),
                            span: call.span,
                        }
                    })?;

                    return self.eval_traditional_function_call(func_def, &call.arguments, &call.span, Some((module_alias.clone(), module_path.clone())), None);
                }

                self.call_evaluated(call)
            }

            // Any other expression: evaluate it and expect a Value::Function
            _ => self.call_evaluated(call),
        }
    }

    /// Evaluate the callee as a value and call it: what a call is when it is
    /// neither a named function nor a module's.
    fn call_evaluated(&mut self, call: &zymbol_ast::FunctionCallExpr) -> Result<Value> {
        let callable_value = self.eval_expr(&call.callable)?;
        match callable_value {
            Value::Function(func) => {
                let mut arg_values = Vec::with_capacity(call.arguments.len());
                for arg in &call.arguments {
                    arg_values.push(self.eval_expr(arg)?);
                }
                self.eval_lambda_call(func, arg_values, &call.span)
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                "expression is not callable".to_string(),
                call.span,
            )),
        }
    }

    /// Convert a named FunctionDef into a first-class FunctionValue.
    ///
    /// It captures nothing: a function sees its parameters, its own names and the
    /// constants (MEM-2), called by its name or through a value. It captured what
    /// its body names from wherever it was read, so with `h(g) { <~ f }` the `g`
    /// that `f` calls was the parameter of `h` (GLB-200), and a function handed
    /// out by a module worked on a copy of the module's state (GLB-201). The call
    /// goes through `run_function`, as a direct one, which has the body.
    pub(crate) fn func_def_to_value(&self, func_def: &Rc<FunctionDef>) -> FunctionValue {
        let FunctionDef::Zymbol { parameters, .. } = func_def.as_ref() else {
            // Native functions cannot be used as first-class values in v0.0.6.
            return FunctionValue {
                identity: crate::FnIdentity::Native,
                params: vec![],
                body: no_body(),
                captures: Rc::new(std::collections::HashMap::new()),
                is_named_fn: false,
                module_aliases: crate::ModuleAliases::default(),
                functions: Default::default(),
            };
        };
        FunctionValue {
            // The DEFINITION, not this conversion: a named function becomes a
            // value afresh on every lookup, so `a = uno` and `b = uno` build two
            // `FunctionValue`s. They are one function because they came from one
            // `Rc<FunctionDef>` (BUG-ZYB-012).
            identity: crate::FnIdentity::Named(Rc::clone(func_def)),
            params: parameters.iter().map(|p| p.name.clone()).collect(),
            body: no_body(),
            captures: Rc::new(std::collections::HashMap::new()),
            is_named_fn: true,
            module_aliases: self.import_aliases.clone(),
            functions: Rc::clone(&self.functions),
        }
    }

    /// Which arguments of a call are lent to their output parameter: the ones
    /// that are a plain variable of the calling frame.
    ///
    /// Not module state (S3): every function of the module can see it, so the
    /// callee could read the original while it was out. It is copied, as
    /// before, and written back on return. Not a constant, and not a name the
    /// frame does not hold — those are evaluated like any argument, which is
    /// where their error is. And not a variable passed as output TWICE in the
    /// same call: the analyser refuses that call (S2), and a program that got
    /// here without it keeps the copies it always had.
    fn lendable_arguments(
        &self,
        parameters: &[zymbol_ast::Parameter],
        arguments: &[zymbol_ast::Expr],
    ) -> Vec<usize> {
        let mut lent: Vec<(usize, &str)> = Vec::new();
        for (i, param) in parameters.iter().enumerate() {
            if !matches!(param.kind, ParameterKind::Output) {
                continue;
            }
            let Some(Expr::Identifier(ident)) = arguments.get(i).map(|a| a.unwrap_group()) else {
                continue;
            };
            let name = ident.name.as_str();
            if ident.hot
                || ident.pre_hot
                || self.is_module_state(name)
                || self.is_const(name)
                || !self.scope_stack.iter().any(|scope| scope.contains_key(name))
            {
                continue;
            }
            lent.push((i, name));
        }
        let twice: Vec<&str> = lent
            .iter()
            .enumerate()
            .filter(|(k, (_, name))| lent[..*k].iter().any(|(_, other)| other == name))
            .map(|(_, (_, name))| *name)
            .collect();
        lent.into_iter()
            .filter(|(_, name)| !twice.contains(name))
            .map(|(i, _)| i)
            .collect()
    }

    /// Helper to evaluate traditional (non-lambda) function calls. A native
    /// function is Rust and does not count as a call of the program (D7).
    pub(crate) fn eval_traditional_function_call(
        &mut self,
        func_def: Rc<FunctionDef>,
        arguments: &[zymbol_ast::Expr],
        span: &Span,
        module_info: Option<(String, std::path::PathBuf)>,
        func_name: Option<&str>,
    ) -> Result<Value> {
        if matches!(func_def.as_ref(), FunctionDef::Native { .. }) {
            return self.eval_traditional_function_call_body(func_def, arguments, span, module_info, func_name);
        }
        self.enter_call(span)?;
        let result = self.eval_traditional_function_call_body(func_def, arguments, span, module_info, func_name);
        self.active_calls -= 1;
        result
    }

    fn eval_traditional_function_call_body(
        &mut self,
        func_def: Rc<FunctionDef>,
        arguments: &[zymbol_ast::Expr],
        span: &Span,
        module_info: Option<(String, std::path::PathBuf)>,
        func_name: Option<&str>,
    ) -> Result<Value> {
        // Native dispatch: evaluate args and invoke the function pointer directly.
        // No scope setup needed — native functions are pure Rust, isolated from interpreter state.
        if let FunctionDef::Native { arity, func, .. } = func_def.as_ref() {
            let expected = *arity;
            let got = arguments.len() as i8;
            if expected >= 0 && got != expected {
                return Err(RuntimeError::Generic {
                    message: format!(
                        "function expects {} argument(s), got {}",
                        expected, got
                    ),
                    span: *span,
                });
            }
            let mut arg_values = Vec::with_capacity(arguments.len());
            for arg in arguments {
                arg_values.push(self.eval_expr(arg)?);
            }
            return func(arg_values, *span);
        }

        // Zymbol function: destructure the enum — unreachable arm is dead code after the guard above.
        let FunctionDef::Zymbol { parameters, .. } = func_def.as_ref() else {
            unreachable!()
        };

        // Check parameter count
        if arguments.len() != parameters.len() {
            return Err(RuntimeError::Generic {
                message: format!(
                    "function expects {} arguments, got {}",
                    parameters.len(),
                    arguments.len()
                ),
                span: *span,
            });
        }

        // QW9: reuse pooled Vec to avoid per-call heap allocation
        let mut arg_values = self.arg_vec_pool.pop().unwrap_or_else(|| Vec::with_capacity(4));
        arg_values.clear();
        if arg_values.capacity() < arguments.len() {
            arg_values.reserve(arguments.len() - arg_values.capacity());
        }
        // An output argument that is a plain variable is LENT to its parameter,
        // not copied into it (GLB-117, decided 2026-10-10). It used to be
        // evaluated like any other — a second reference to the collection —
        // and written back on return, so for as long as the call lasted the
        // caller's variable and the parameter were two owners and the first
        // edit inside the function copied all of it: one write through `<~`
        // cost the size of the collection, every call.
        //
        // The value is moved out of the caller only after every other argument
        // has been read: `g(d<~, d)` hands the second one what `d` held before
        // the call. Nothing can look at the caller's variable while it is out —
        // the caller is suspended, and a function does not see the variables of
        // whoever called it (MEM-2).
        let lent: Vec<usize> = if parameters.iter().any(|p| matches!(p.kind, ParameterKind::Output)) {
            self.lendable_arguments(parameters, arguments)
        } else {
            Vec::new()
        };
        for (i, arg) in arguments.iter().enumerate() {
            if lent.contains(&i) {
                arg_values.push(Value::Unit);
            } else {
                arg_values.push(self.eval_expr(arg)?);
            }
        }
        for &i in &lent {
            if let Expr::Identifier(ident) = arguments[i].unwrap_group() {
                if let Some(slot) = self.get_variable_mut(&ident.name) {
                    arg_values[i] = std::mem::replace(slot, Value::Unit);
                }
            }
        }

        self.run_function(Rc::clone(&func_def), arguments, arg_values, lent, module_info, func_name, None)
    }

    /// Run a function of the program over arguments that have a value already.
    ///
    /// `arguments` is where an output parameter is written back, and `lent` which
    /// of them were moved out of the caller. Both are empty for a call through a
    /// value (`f = g  f(1)`, `arr$> g`), which gives `through`: the value knows the
    /// file it was written in, and the caller may be another.
    #[allow(clippy::too_many_arguments)]
    fn run_function(
        &mut self,
        func_def: Rc<FunctionDef>,
        arguments: &[zymbol_ast::Expr],
        mut arg_values: Vec<Value>,
        lent: Vec<usize>,
        module_info: Option<(String, std::path::PathBuf)>,
        func_name: Option<&str>,
        through: Option<&FunctionValue>,
    ) -> Result<Value> {
        let FunctionDef::Zymbol { parameters, body, origin_module_path, auto_free } = func_def.as_ref() else {
            unreachable!()
        };

        // Determine the module whose state this frame executes against (MM-2):
        // - alias:: calls carry module_info (re-export adapters redirect via
        //   origin_module_path — BUG-001);
        // - bare-name intra-module calls (private helpers, exported siblings)
        //   carry only origin_module_path.
        // Main-script functions have origin_module_path = Some(main.zy), which is
        // NOT in loaded_modules, so they resolve to None (script path below).
        // The file this body's line numbers belong to. `origin_module_path` is
        // set for every Zymbol function — a module's, and the main script's too
        // — which is exactly the question an error needs answered.
        let body_file: Option<std::path::PathBuf> = origin_module_path.clone();

        let module_ctx_path: Option<std::path::PathBuf> = if let Some((_, module_path)) = &module_info {
            Some(origin_module_path.as_ref().unwrap_or(module_path).clone())
        } else {
            origin_module_path
                .as_ref()
                .filter(|p| self.loaded_modules.contains_key(p.as_path()))
                .cloned()
        };

        // A named function CAPTURES what its body reads from the file, exactly
        // as a lambda does (ERROR-ZYB-002). Computed BEFORE `take_call_state`,
        // which swaps the scope stack away — and read from `file_vars` rather
        // than from the caller's scope, because capturing from the CALLER would
        // be dynamic scoping: `f` called inside `g` would see `g`'s locals.
        //
        // A function that names nothing from outside collects nothing and pays
        // nothing, which is almost all of them.
        let captured: Vec<(String, Value)> = if self.file_vars.is_empty() {
            Vec::new()
        } else {
            let free_names = self.free_names_of(&func_def, parameters, body);
            free_names
                .iter()
                .filter_map(|name| {
                    self.file_vars.get(name).map(|v| (name.clone(), v.clone()))
                })
                .collect()
        };

        // B2: zero-copy save + fresh isolated scope (see take_call_state)
        let saved = self.take_call_state();

        // If this is a module function call, restore the module's execution context.
        // BUG-01: alias:: calls also swap self.functions with the module's full
        // function table so intra-module calls resolve correctly inside the body.
        // G17 fix: script-level functions inherit the caller's import_aliases so
        // module calls (ollama::fn, ui::fn, etc.) resolve correctly.
        let saved_functions = if let Some(ctx_path) = &module_ctx_path {
            let want_functions = module_info.is_some();
            let prepared = self.loaded_modules.get_mut(ctx_path).map(|module| {
                (
                    // The module's table itself, not a copy of what the body
                    // names: it is this frame's outermost scope until the frame
                    // ends or calls something (see `Interpreter::module_scope`).
                    std::mem::take(&mut module.all_variables),
                    std::mem::take(&mut module.dead_variables),
                    module.const_names.clone(),
                    module.import_aliases.clone(),
                    want_functions.then(|| Rc::clone(&module.all_functions)),
                )
            });
            if let Some((vars, dead, const_names, import_aliases, all_functions)) = prepared {
                self.module_dead = dead;
                // [the module's table, the frame's own scope]. Parameters and
                // locals go in the second, so a parameter called like one of
                // the module's variables hides it and is never mistaken for it
                // (ZYTW-008); MM-4: the module's constants stay immutable in
                // its functions even when static analysis was skipped.
                let frame_scope = std::mem::replace(&mut self.scope_stack[0], vars);
                self.scope_stack.push(frame_scope);
                self.has_any_const |= !const_names.is_empty();
                let frame_consts = std::mem::replace(&mut self.const_vars_stack[0], const_names);
                self.const_vars_stack.push(frame_consts);
                self.mutable_vars_stack.push(HashSet::new());
                self.module_scope = true;
                // A name the module has is the module's, whatever the file
                // that imported it calls its own variables: the module's value
                // used to be written over the capture, and would now sit
                // under it.
                for (name, value) in captured {
                    if !self.scope_stack[0].contains_key(&name) {
                        self.set_variable_new(&name, value);
                    }
                }
                self.import_aliases = import_aliases;
                self.current_module_path = Some(ctx_path.clone());
                // Swap in the module's complete function table; save caller's.
                // Intra-module calls need no swap — the outer alias:: call did it.
                all_functions.map(|t| std::mem::replace(&mut self.functions, t))
            } else {
                None
            }
        } else {
            // Script-level function call (no module context).
            // B4: pre-alloc scope capacity to avoid rehashing on parameter binding
            if let Some(scope) = self.scope_stack.last_mut() {
                scope.reserve(parameters.len() + captured.len());
            }
            // Captures go in BEFORE the parameters, so a parameter of the same
            // name shadows one.
            for (name, value) in captured {
                self.set_variable_new(&name, value);
            }
            // Inherit caller's import aliases so module calls (alias::fn()) resolve correctly.
            self.import_aliases = match through {
                Some(func) => func.module_aliases.clone(),
                None => saved.import_aliases.clone(),
            };
            // Forward constants (:=) visible in the caller's frame into the fresh
            // isolated scope, and re-mark them (MM-9) so the next frame in the
            // chain forwards them again. Root-scope constants additionally resolve
            // through global_consts at any depth; this loop covers block-local
            // constants declared before the call site.
            // Not through a value: the caller may be another file, and its
            // constants are none of this function's.
            let forwarded = if through.is_some() { 0 } else { saved.scope_stack.len() };
            for (scope, const_set) in saved.scope_stack.iter().zip(saved.const_vars_stack.iter()).take(forwarded) {
                for const_name in const_set {
                    if let Some(value) = scope.get(const_name) {
                        self.set_variable(const_name, value.clone());
                        self.mark_const(const_name.clone());
                    }
                }
            }
            None
        };
        let saved_functions = saved_functions.or_else(|| through.and_then(|func| self.enter_file_of(func)));

        // QW8: move values out of arg_values instead of cloning
        // set_variable_new: skip scope-stack scan for Normal params (fresh isolated scope)
        for (i, param) in parameters.iter().enumerate() {
            let arg_value = std::mem::replace(&mut arg_values[i], Value::Unit);
            // A parameter may shadow a forwarded constant of the same name —
            // it must stay assignable inside the body (MM-9).
            self.unmark_const(&param.name);
            match param.kind {
                ParameterKind::Normal => {
                    self.set_variable_new(&param.name, arg_value);
                }
                ParameterKind::Mutable => {
                    self.mark_mutable(param.name.clone());
                    self.set_variable_new(&param.name, arg_value);
                }
                ParameterKind::Output => {
                    self.mark_mutable(param.name.clone());
                    self.set_variable_new(&param.name, arg_value);
                }
            }
        }

        // QW9: return the drained Vec to the pool (QW8 left Value::Unit sentinels)
        arg_values.clear();
        if self.arg_vec_pool.len() < 32 { self.arg_vec_pool.push(arg_values); }

        // QW17: set current_function so Statement::Return can detect tail calls
        let prev_fn = self.current_function.take();
        self.current_function = func_name.map(|s| s.to_string());

        // MoveOrClone guard: names that must survive the return statement because
        // something after it still reads them from this frame's scope — output
        // params (QW13): the writeback loop below copies them out.
        let prev_guard = std::mem::take(&mut self.move_guard_names);
        for param in parameters {
            if matches!(param.kind, ParameterKind::Output) {
                self.move_guard_names.insert(param.name.clone());
            }
        }

        // QW1: execute_block_no_scope — take_call_state already owns scope[0] (params).
        // QW17: TCO loop — if tco_pending is set after execution, rebind params and restart.
        let call_line = self.cur_stmt_line;
        let return_value = 'tco: loop {
            if let Err(e) = self.execute_body_scheduled(body, auto_free) {
                // What was lent goes back as the function left it: it worked on
                // the caller's own value, so what it wrote before failing is
                // written (S1). So is the module's state: the frame worked
                // on the module's own table, which goes back as it is.
                let returned: Vec<(String, Value)> = lent
                    .iter()
                    .filter_map(|&i| match arguments[i].unwrap_group() {
                        Expr::Identifier(ident) => Some((
                            ident.name.clone(),
                            self.take_variable(&parameters[i].name).unwrap_or(Value::Unit),
                        )),
                        _ => None,
                    })
                    .collect();
                // L16 fix: the caller's scope_stack was swapped out by
                // take_call_state — restore the full caller state before
                // propagating, or every outer variable vanishes after the
                // error is caught by an enclosing `!?`.
                self.current_function = prev_fn;
                self.move_guard_names = prev_guard;
                self.check_in_module_scope();
                self.restore_call_state(saved);
                for (name, value) in returned {
                    self.set_variable(&name, value);
                }
                if let Some(caller_functions) = saved_functions {
                    self.functions = caller_functions;
                }
                // The innermost frame that knows the file names it. A module
                // function's body lines are lines of the module, not of the
                // script that called it, and `locate` leaves an already-located
                // error alone — so the file reported is the one the error was
                // raised in, however deep the call chain.
                let where_from = body_file.as_deref().or(self.current_file.as_deref());
                return Err(match where_from {
                    Some(f) => e.locate(f, self.cur_stmt_line),
                    None => e,
                });
            }

            if self.tco_pending {
                self.tco_pending = false;
                // Rebind parameters to tco_args
                // Move tco_args into params (no clone — QW8 semantics for TCO)
                let tco_args = std::mem::take(&mut self.tco_args);
                for (param, val) in parameters.iter().zip(tco_args) {
                    self.set_variable(&param.name, val);
                }
                // Clear the Return control flow set by the TCO trigger
                self.clear_control_flow();
                continue 'tco;
            }

            // Extract return value
            break 'tco match std::mem::replace(&mut self.control_flow, ControlFlow::None) {
                ControlFlow::Return(val) => {
                    self.has_control_flow = false;
                    val.unwrap_or(Value::Unit)
                }
                _ => Value::Unit,
            };
        };

        self.current_function = prev_fn;
        self.move_guard_names = prev_guard;

        // The module's table goes back to the store before this frame's scopes
        // are recycled. It was the only copy, so there is nothing to compare
        // and nothing to write back.
        self.check_in_module_scope();

        // QW2: lazy output-param collection — only allocate if function has output params.
        // Eliminates HashMap::new() on every call (most functions have no output params).
        let has_output_params = parameters.iter().any(|p| matches!(p.kind, ParameterKind::Output));
        if has_output_params {
            let mut updates = Vec::new();
            for (i, param) in parameters.iter().enumerate() {
                if matches!(param.kind, ParameterKind::Output) {
                    if let Some(Expr::Identifier(ident)) = arguments.get(i).map(|a| a.unwrap_group()) {
                        // Moved, not cloned: this frame is over.
                        let value = self.take_variable(&param.name).unwrap_or(Value::Unit);
                        updates.push((ident.name.clone(), value));
                    }
                }
            }
            self.restore_call_state(saved);
            for (name, value) in updates {
                self.set_variable(&name, value);
            }
        } else {
            self.restore_call_state(saved);
        }

        // BUG-01: restore caller's function table after module function execution
        if let Some(caller_functions) = saved_functions {
            self.functions = caller_functions;
        }

        // Returned: the line is the caller's again, so an error raised after
        // the call in the same statement names that statement (GLB-106).
        self.cur_stmt_line = call_line;
        Ok(return_value)
    }
}

/// The body of a function value whose definition has it.
fn no_body() -> zymbol_ast::LambdaBody {
    zymbol_ast::LambdaBody::Block(zymbol_ast::Block::new(vec![], zymbol_span::Span::new(
        zymbol_span::Position::start(),
        zymbol_span::Position::start(),
        zymbol_span::FileId(0),
    )))
}

// ── Free-variable collection for efficient closure capture ────────────────────
// Walks the lambda body AST and collects all identifier names that are not
// lambda parameters (locals). Only these names need to be captured from scope.

fn collect_refs_in_body(
    body: &zymbol_ast::LambdaBody,
    locals: &HashSet<&str>,
    refs: &mut HashSet<String>,
) {
    match body {
        zymbol_ast::LambdaBody::Expr(e) => collect_refs_in_expr(e, locals, refs),
        zymbol_ast::LambdaBody::Block(block) => {
            let mut block_locals = locals.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
            collect_refs_in_stmts(&block.statements, &mut block_locals, refs);
        }
    }
}

fn collect_refs_in_expr(
    expr: &Expr,
    locals: &HashSet<&str>,
    refs: &mut HashSet<String>,
) {
    match expr {
        // Grouping parens are transparent
        Expr::Group(group) => collect_refs_in_expr(&group.expr, locals, refs),
        Expr::Identifier(id) => {
            if !locals.contains(id.name.as_str()) {
                refs.insert(id.name.clone());
            }
        }
        Expr::Binary(b) => {
            collect_refs_in_expr(&b.left, locals, refs);
            collect_refs_in_expr(&b.right, locals, refs);
        }
        Expr::Unary(u) => collect_refs_in_expr(&u.operand, locals, refs),
        Expr::FunctionCall(call) => {
            collect_refs_in_expr(&call.callable, locals, refs);
            for arg in &call.arguments { collect_refs_in_expr(arg, locals, refs); }
        }
        Expr::ArrayLiteral(arr) => {
            for e in &arr.elements { collect_refs_in_expr(e, locals, refs); }
        }
        Expr::Tuple(t) => {
            for e in &t.elements { collect_refs_in_expr(e, locals, refs); }
        }
        Expr::NamedTuple(nt) => {
            for (_, v) in &nt.fields { collect_refs_in_expr(v, locals, refs); }
        }
        Expr::MemberAccess(m) => collect_refs_in_expr(&m.object, locals, refs),
        Expr::Index(idx) => {
            collect_refs_in_expr(&idx.array, locals, refs);
            collect_refs_in_expr(&idx.index, locals, refs);
        }
        Expr::Range(r) => {
            collect_refs_in_expr(&r.start, locals, refs);
            collect_refs_in_expr(&r.end, locals, refs);
            if let Some(s) = &r.step { collect_refs_in_expr(s, locals, refs); }
        }
        Expr::Match(m) => {
            collect_refs_in_expr(&m.scrutinee, locals, refs);
            for case in &m.cases {
                if let Some(v) = &case.value { collect_refs_in_expr(v, locals, refs); }
                if let Some(block) = &case.block {
                    let mut bl = locals.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
                    collect_refs_in_stmts(&block.statements, &mut bl, refs);
                }
            }
        }
        Expr::Lambda(lam) => {
            // Nested lambda: its params shadow the current locals
            let mut inner_locals = locals.clone();
            let owned: Vec<String> = lam.params.clone();
            for p in &owned { inner_locals.insert(p.as_str()); }
            collect_refs_in_body(&lam.body, &inner_locals, refs);
        }
        Expr::CollectionLength(op) => collect_refs_in_expr(&op.collection, locals, refs),
        Expr::CollectionAppend(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.element, locals, refs);
        }
        Expr::CollectionInsert(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.index, locals, refs);
            collect_refs_in_expr(&op.element, locals, refs);
        }
        Expr::CollectionRemoveValue(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.value, locals, refs);
        }
        Expr::CollectionRemoveAll(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.value, locals, refs);
        }
        Expr::CollectionRemoveAt(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.index, locals, refs);
        }
        Expr::CollectionRemoveRange(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            if let Some(s) = &op.start { collect_refs_in_expr(s, locals, refs); }
            if let Some(e) = &op.end { collect_refs_in_expr(e, locals, refs); }
        }
        Expr::CollectionContains(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.element, locals, refs);
        }
        Expr::CollectionUpdate(op) => {
            collect_refs_in_expr(&op.target, locals, refs);
            collect_refs_in_expr(&op.value, locals, refs);
        }
        Expr::CollectionSlice(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            if let Some(s) = &op.start { collect_refs_in_expr(s, locals, refs); }
            if let Some(e) = &op.end { collect_refs_in_expr(e, locals, refs); }
        }
        Expr::CollectionMap(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.lambda, locals, refs);
        }
        Expr::CollectionFilter(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.lambda, locals, refs);
        }
        Expr::CollectionReduce(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.initial, locals, refs);
            collect_refs_in_expr(&op.lambda, locals, refs);
        }
        Expr::CollectionSortAsc(op) | Expr::CollectionSortDesc(op) | Expr::CollectionSortCustom(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            if let Some(ref cmp) = op.comparator { collect_refs_in_expr(cmp, locals, refs); }
        }
        Expr::NumericEval(op)    => collect_refs_in_expr(&op.expr, locals, refs),
        Expr::TypeMetadata(op)   => collect_refs_in_expr(&op.expr, locals, refs),
        Expr::Format(op)         => {
            collect_refs_in_expr(&op.expr, locals, refs);
            if let Some(zymbol_ast::Precision::Dynamic(e)) = op.precision.as_ref().map(|p| p.precision()) {
                collect_refs_in_expr(e, locals, refs);
            }
        }
        Expr::BaseConversion(op) => collect_refs_in_expr(&op.expr, locals, refs),
        Expr::Round(op)          => {
            collect_refs_in_expr(&op.expr, locals, refs);
            if let zymbol_ast::Precision::Dynamic(e) = &op.precision {
                collect_refs_in_expr(e, locals, refs);
            }
        }
        Expr::Trunc(op)          => {
            collect_refs_in_expr(&op.expr, locals, refs);
            if let zymbol_ast::Precision::Dynamic(e) = &op.precision {
                collect_refs_in_expr(e, locals, refs);
            }
        }
        Expr::ErrorCheck(op)     => collect_refs_in_expr(&op.expr, locals, refs),
        Expr::ErrorConstruct(e)  => collect_refs_in_expr(&e.message, locals, refs),
        Expr::ErrorPropagate(op) => collect_refs_in_expr(&op.expr, locals, refs),
        Expr::Pipe(pipe) => {
            collect_refs_in_expr(&pipe.left, locals, refs);
            collect_refs_in_expr(&pipe.callable, locals, refs);
            for arg in &pipe.arguments {
                if let zymbol_ast::PipeArg::Expr(e) = arg { collect_refs_in_expr(e, locals, refs); }
            }
        }
        Expr::CollectionFindAll(op) => {
            collect_refs_in_expr(&op.collection, locals, refs);
            collect_refs_in_expr(&op.value, locals, refs);
        }
        Expr::StringRepeat(op) => {
            collect_refs_in_expr(&op.string, locals, refs);
            collect_refs_in_expr(&op.count, locals, refs);
        }
        Expr::StringReplace(op) => {
            collect_refs_in_expr(&op.string, locals, refs);
            collect_refs_in_expr(&op.pattern, locals, refs);
            collect_refs_in_expr(&op.replacement, locals, refs);
            if let Some(c) = &op.count { collect_refs_in_expr(c, locals, refs); }
        }
        Expr::StringSplit(op) => {
            collect_refs_in_expr(&op.string, locals, refs);
            collect_refs_in_expr(&op.delimiter, locals, refs);
        }
        Expr::ConcatBuild(op) => {
            collect_refs_in_expr(&op.base, locals, refs);
            for item in &op.items { collect_refs_in_expr(item, locals, refs); }
        }
        Expr::NumericCast(op) => collect_refs_in_expr(&op.expr, locals, refs),
        Expr::DeepIndex(di) => {
            collect_refs_in_expr(&di.array, locals, refs);
            for step in &di.path.steps {
                collect_refs_in_expr(&step.index, locals, refs);
                if let Some(end) = &step.range_end { collect_refs_in_expr(end, locals, refs); }
            }
        }
        Expr::FlatExtract(fe) => {
            collect_refs_in_expr(&fe.array, locals, refs);
            for path in &fe.paths {
                for step in &path.steps {
                    collect_refs_in_expr(&step.index, locals, refs);
                    if let Some(end) = &step.range_end { collect_refs_in_expr(end, locals, refs); }
                }
            }
        }
        Expr::StructuredExtract(se) => {
            collect_refs_in_expr(&se.array, locals, refs);
            for group in &se.groups {
                for path in &group.paths {
                    for step in &path.steps {
                        collect_refs_in_expr(&step.index, locals, refs);
                        if let Some(end) = &step.range_end { collect_refs_in_expr(end, locals, refs); }
                    }
                }
            }
        }
        // Literals and shell exprs have no capturable sub-expressions
        // A name read inside a string is a reference like any other. Leaving
        // it out meant `"{log}{s}"` in a lambda never captured `log`, and the
        // interpolation kept `{log}` as text (ZYTW-005).
        Expr::Literal(lit) => {
            if let zymbol_common::Literal::InterpolatedString(s) = &lit.value {
                for name in zymbol_semantic::interpolated_names(s) {
                    if !locals.contains(name.as_str()) {
                        refs.insert(name);
                    }
                }
            }
        }
        Expr::Execute(_) | Expr::BashExec(_) | Expr::TerminalSize(_) => {}
    }
}

impl<W: Write> Interpreter<W> {
    /// The names a named function's body reads from outside itself, computed
    /// once per definition and cached against it.
    ///
    /// Walking the body is O(body); doing it per call made a recursive function
    /// re-derive its own answer on every invocation, which cost
    /// `bench_recursion` 32% the day named functions started capturing
    /// (ERROR-ZYB-002). The answer depends on the definition alone, so it is
    /// computed from it once. Sorted, so a capture set is the same on every
    /// run: a `HashSet`'s iteration order is not.
    fn free_names_of(
        &mut self,
        func_def: &Rc<FunctionDef>,
        parameters: &[zymbol_ast::Parameter],
        body: &zymbol_ast::Block,
    ) -> Rc<Vec<String>> {
        let key = Rc::as_ptr(func_def) as usize;
        if let Some((_, names)) = self.free_names_cache.get(&key) {
            return Rc::clone(names);
        }
        let mut refs = HashSet::new();
        let mut locals: HashSet<String> = parameters.iter().map(|p| p.name.clone()).collect();
        collect_refs_in_stmts(&body.statements, &mut locals, &mut refs);
        let mut names: Vec<String> = refs.into_iter().collect();
        names.sort_unstable();
        let names = Rc::new(names);
        self.free_names_cache
            .insert(key, (Rc::clone(func_def), Rc::clone(&names)));
        names
    }
}

fn collect_refs_in_stmts(
    stmts: &[zymbol_ast::Statement],
    locals: &mut HashSet<String>,
    refs: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            zymbol_ast::Statement::Assignment(a) => {
                collect_refs_in_expr(&a.value, &locals.iter().map(|s| s.as_str()).collect(), refs);
                locals.insert(a.name.clone());
            }
            zymbol_ast::Statement::ConstDecl(c) => {
                collect_refs_in_expr(&c.value, &locals.iter().map(|s| s.as_str()).collect(), refs);
                locals.insert(c.name.clone());
            }
            zymbol_ast::Statement::Expr(es) => {
                collect_refs_in_expr(&es.expr, &locals.iter().map(|s| s.as_str()).collect(), refs);
            }
            zymbol_ast::Statement::Output(o) => {
                for item in &o.exprs {
                    collect_refs_in_expr(item, &locals.iter().map(|s| s.as_str()).collect(), refs);
                }
            }
            zymbol_ast::Statement::If(if_stmt) => {
                collect_refs_in_expr(&if_stmt.condition, &locals.iter().map(|s| s.as_str()).collect(), refs);
                let mut bl = locals.clone();
                collect_refs_in_stmts(&if_stmt.then_block.statements, &mut bl, refs);
            }
            zymbol_ast::Statement::Return(r) => {
                if let Some(v) = &r.value {
                    collect_refs_in_expr(v, &locals.iter().map(|s| s.as_str()).collect(), refs);
                }
            }
            zymbol_ast::Statement::Loop(l) => {
                let mut bl = locals.clone();
                collect_refs_in_stmts(&l.body.statements, &mut bl, refs);
            }
            zymbol_ast::Statement::DestructureAssign(d) => {
                collect_refs_in_expr(&d.value, &locals.iter().map(|s| s.as_str()).collect(), refs);
            }
            _ => {}  // Break, Continue, Newline, etc. have no expressions
        }
    }
}
