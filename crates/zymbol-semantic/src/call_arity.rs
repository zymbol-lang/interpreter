//! Argument counts for the functions an `alias::` prefix can reach.
//!
//! A call to a local function is checked against its declaration by
//! [`TypeChecker`](crate::TypeChecker): `f("a", "b")` where `f` takes one
//! parameter is a hard error. The same call written `m::f("a", "b")` was not
//! checked at all — the type checker only ever looked at a bare identifier as
//! the callable, so every qualified call was a blind spot. The mistake then
//! survived `zymbol check` and surfaced only when the program ran, and only if
//! that branch ran: the bug this module exists for sat in a "server not
//! reachable" arm, the one path nobody exercises.
//!
//! Resolving `alias::f` to a parameter count needs the module's source, so the
//! table is built here and handed to the type checker with
//! [`TypeChecker::set_module_arities`](crate::TypeChecker::set_module_arities)
//! rather than looked up mid-traversal. The type checker stays free of file
//! I/O, and the LSP can supply the same table from unsaved editor buffers
//! instead of from disk.
//!
//! Two sources feed it:
//!
//! - `std/` modules are native, and `zymbol_common::stdlib` already records an
//!   arity per function — `-1` for the variadic ones such as `net::get`, which
//!   accepts a URL with or without a header map.
//! - A user module is parsed, and each name in its export block is matched to
//!   the declaration it exports. A re-export (`t::width => ancho`) is followed
//!   to the module it came from, up to [`MAX_REEXPORT_DEPTH`] hops.
//!
//! Anything that cannot be resolved statically — a missing file, a parse error,
//! an alias bound to a module that re-exports through a cycle — contributes no
//! entry. A call is only ever reported when the arity is known, so an
//! unresolvable import degrades to today's behaviour instead of inventing an
//! error.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use zymbol_ast::{ExportItem, ImportStmt, Program, Statement};
use zymbol_common::stdlib;

/// Parameter counts for one module's exported functions, keyed by the name a
/// caller writes after `::`. A `-1` marks a variadic function, which accepts
/// any number of arguments and is therefore never reported.
pub type ModuleArities = HashMap<String, i32>;

/// Exported-function arities per import alias.
pub type AliasArities = HashMap<String, ModuleArities>;

/// How many re-export hops to follow before giving up.
///
/// An i18n layer module is one hop (`capa_es` re-exports `std/term`); a stack of
/// them is a handful. The limit is what stops a cycle — `a` re-exporting from
/// `b` while `b` re-exports from `a` — from recursing forever. Circular imports
/// are reported separately by [`ModuleAnalyzer`](crate::ModuleAnalyzer); here
/// the only job is to terminate.
const MAX_REEXPORT_DEPTH: usize = 8;

/// What has already been resolved, by file and depth: a layer that re-exports
/// N names of one module asks for that module N times (GLB-142). The depth is
/// part of the key so that the answer stays the one it was even in a chain
/// longer than `MAX_REEXPORT_DEPTH`, where the depth decides what is cut off.
type Memo<T> = HashMap<(PathBuf, usize), Option<T>>;

/// The module tables of a whole check, built once per file however many files
/// import it.
///
/// Every file being checked needs the arities, output slots and exports of its
/// own imports, and each table reads and parses the module it describes. A
/// module with k importers was therefore parsed 3 k times by `zymbol check`
/// (GLB-143), and a re-export layer parsed its source once per name
/// (GLB-142). One `ModuleTables` parses each file once and keeps what it
/// resolved; `zymbol check` keeps one for the whole run. The free functions
/// [`module_arities`], [`module_out_slots`] and [`module_exports`] each use a
/// fresh one.
///
/// It reads the files once: an edit made on disk after a file was first read is
/// not seen by the same `ModuleTables`. The LSP, which checks one buffer at a
/// time against files that change, uses the free functions.
#[derive(Default)]
pub struct ModuleTables {
    parsed: HashMap<PathBuf, Option<std::rc::Rc<Program>>>,
    arities: Memo<ModuleArities>,
    exports: Memo<ModuleExports>,
    out_slots: Memo<ModuleOutSlots>,
}

impl ModuleTables {
    pub fn new() -> Self {
        Self::default()
    }

    /// A module file, read and parsed the first time it is asked for.
    fn program(&mut self, path: &Path) -> Option<std::rc::Rc<Program>> {
        if let Some(known) = self.parsed.get(path) {
            return known.clone();
        }
        let program = std::fs::read_to_string(path).ok().and_then(|source| {
            note_parsed(path);
            parse(&source)
        }).map(std::rc::Rc::new);
        self.parsed.insert(path.to_path_buf(), program.clone());
        program
    }

    /// [`module_arities`], with what this object already resolved.
    pub fn arities(&mut self, imports: &[ImportStmt], base_dir: &Path) -> AliasArities {
        let mut table = AliasArities::new();
        for import in imports {
            if let Some(arities) = arities_of_import(import, base_dir, 0, self) {
                table.insert(import.alias.clone(), arities);
            }
        }
        table
    }

    /// [`module_exports`], with what this object already resolved.
    pub fn exports(&mut self, imports: &[ImportStmt], base_dir: &Path) -> AliasExports {
        let mut table = AliasExports::new();
        for import in imports {
            if import.path.is_stdlib() {
                continue;
            }
            if let Some(exports) = exports_of_import(import, base_dir, 0, self) {
                table.insert(import.alias.clone(), exports);
            }
        }
        table
    }

    /// [`module_out_slots`], with what this object already resolved.
    pub fn out_slots(&mut self, imports: &[ImportStmt], base_dir: &Path) -> AliasOutSlots {
        let mut table = AliasOutSlots::new();
        for import in imports {
            if import.path.is_stdlib() {
                continue;
            }
            let Some(path) = import.path.resolve_from(base_dir) else { continue };
            let Some(slots) = out_slots_of_file(&path, 0, self) else { continue };
            if !slots.is_empty() {
                table.insert(import.alias.clone(), slots);
            }
        }
        table
    }
}

/// Build the arity table for every import in `program`.
///
/// `base_dir` is the directory the file being checked lives in — the same base
/// `ModulePath::resolve_from` takes, so an import resolves to the file the
/// interpreter and the VM would load.
pub fn module_arities(imports: &[ImportStmt], base_dir: &Path) -> AliasArities {
    ModuleTables::new().arities(imports, base_dir)
}

/// Arities exported by the module one import points at, native or on disk.
fn arities_of_import(import: &ImportStmt, base_dir: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleArities> {
    if import.path.is_stdlib() {
        let path = format!("std/{}", import.path.components[1..].join("/"));
        let module = stdlib::module(&path)?;
        return Some(
            module
                .functions
                .iter()
                .map(|f| (f.name.to_string(), f.arity))
                .collect(),
        );
    }

    let resolved = import.path.resolve_from(base_dir)?;
    arities_of_file(&resolved, depth, tables)
}

/// Arities exported by a module file.
///
/// Only the names in the export block are collected: a private helper is not
/// reachable through the alias, so recording it would let a typo that happens
/// to match one pass as a real call.
fn arities_of_file(path: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleArities> {
    let key = (path.to_path_buf(), depth);
    if let Some(known) = tables.arities.get(&key) {
        return known.clone();
    }
    let arities = arities_of_file_uncached(path, depth, tables);
    tables.arities.insert(key, arities.clone());
    arities
}

fn arities_of_file_uncached(path: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleArities> {
    if depth > MAX_REEXPORT_DEPTH {
        return None;
    }

    let program = tables.program(path)?;
    let module_decl = program.module_decl.as_ref()?;
    let export_block = module_decl.export_block.as_ref()?;

    // Parameter counts of everything declared in the module, exported or not —
    // the export block names them, and a rename points back to the original.
    let declared: HashMap<&str, i32> = program
        .statements
        .iter()
        .filter_map(|stmt| match stmt {
            Statement::FunctionDecl(decl) => {
                Some((decl.name.as_str(), decl.parameters.len() as i32))
            }
            _ => None,
        })
        .collect();

    let module_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut arities = ModuleArities::new();

    for item in &export_block.items {
        match item {
            ExportItem::Own { name, rename, .. } => {
                if let Some(&arity) = declared.get(name.as_str()) {
                    let public = rename.as_ref().unwrap_or(name);
                    arities.insert(public.clone(), arity);
                }
            }

            // `t::width => ancho` — the arity lives in whatever `t` resolves
            // to, so follow the import that bound `t` inside *this* module.
            ExportItem::ReExport {
                module_alias,
                item_name,
                rename,
                ..
            } => {
                let Some(source_import) =
                    program.imports.iter().find(|i| &i.alias == module_alias)
                else {
                    continue;
                };
                let Some(source_arities) = arities_of_import(source_import, module_dir, depth + 1, tables)
                else {
                    continue;
                };
                if let Some(&arity) = source_arities.get(item_name.as_str()) {
                    let public = rename.as_ref().unwrap_or(item_name);
                    arities.insert(public.clone(), arity);
                }
            }
        }
    }

    Some(arities)
}

// How many times each module file was parsed here, for the test that holds
// GLB-142: a re-export layer used to parse its source module once per name.
#[cfg(test)]
thread_local! {
    static PARSED: std::cell::RefCell<HashMap<PathBuf, usize>> = std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
fn note_parsed(path: &Path) {
    PARSED.with(|p| *p.borrow_mut().entry(path.to_path_buf()).or_insert(0) += 1);
}

#[cfg(not(test))]
fn note_parsed(_path: &Path) {}

/// Parse module source, discarding the diagnostics.
///
/// A module that does not parse is reported by whichever check follows the
/// import; contributing no arities here just means its callers are not checked.
fn parse(source: &str) -> Option<Program> {
    let (tokens, _) = zymbol_lexer::Lexer::new(source, zymbol_span::FileId(0)).tokenize();
    zymbol_parser::Parser::new(tokens).parse().ok()
}

/// Resolve a module file to its exported arities, for callers that already know
/// the path — the LSP, which holds resolved module paths in its document cache.
pub fn arities_of_module_file(path: &Path) -> Option<ModuleArities> {
    arities_of_file(path, 0, &mut ModuleTables::new())
}

// ── What each alias exports, by kind ─────────────────────────────────────────
//
// ZYVM-008, decided 2026-09-26: a member the module does not export — `m.nada`,
// `m::nada()` — is refused before the program runs, in all three engines and in
// `zymbol check`, the way an undefined local name already was. The VM refused
// the read at compile time and with no location; the tree-walker and zyjs
// refused it only when the line ran, so in a branch that never ran they said
// nothing; and a missing function was refused at run time by all three.
//
// Only user modules: a `std/` alias is checked by `check_stdlib_access`, with
// its own words. A module whose export block cannot be resolved in full — a
// missing file, a parse error, a re-export that leads nowhere, a name that is
// neither a function nor a constant — contributes nothing, so a use of it is
// left to run time instead of refused on a guess.

/// The names one module exports, split by how they are reached: a constant is
/// read with `.`, a function is called with `::`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleExports {
    pub constants: std::collections::BTreeSet<String>,
    pub functions: std::collections::BTreeSet<String>,
}

/// The same, per import alias.
pub type AliasExports = HashMap<String, ModuleExports>;

/// Build the export table for every user-module import in `program`.
pub fn module_exports(imports: &[ImportStmt], base_dir: &Path) -> AliasExports {
    ModuleTables::new().exports(imports, base_dir)
}

fn exports_of_import(import: &ImportStmt, base_dir: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleExports> {
    if import.path.is_stdlib() {
        let path = format!("std/{}", import.path.components[1..].join("/"));
        let module = stdlib::module(&path)?;
        return Some(ModuleExports {
            constants: module.constants.iter().map(|c| c.to_string()).collect(),
            functions: module.functions.iter().map(|f| f.name.to_string()).collect(),
        });
    }
    let resolved = import.path.resolve_from(base_dir)?;
    exports_of_file(&resolved, depth, tables)
}

fn exports_of_file(path: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleExports> {
    let key = (path.to_path_buf(), depth);
    if let Some(known) = tables.exports.get(&key) {
        return known.clone();
    }
    let exports = exports_of_file_uncached(path, depth, tables);
    tables.exports.insert(key, exports.clone());
    exports
}

fn exports_of_file_uncached(path: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleExports> {
    if depth > MAX_REEXPORT_DEPTH {
        return None;
    }
    let program = tables.program(path)?;
    let module_decl = program.module_decl.as_ref()?;
    let export_block = module_decl.export_block.as_ref()?;

    let mut functions = std::collections::HashSet::new();
    let mut constants = std::collections::HashSet::new();
    for stmt in &program.statements {
        match stmt {
            Statement::FunctionDecl(decl) => { functions.insert(decl.name.as_str()); }
            Statement::ConstDecl(decl) => { constants.insert(decl.name.as_str()); }
            _ => {}
        }
    }

    let module_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut exports = ModuleExports::default();
    for item in &export_block.items {
        match item {
            ExportItem::Own { name, rename, .. } => {
                let public = rename.clone().unwrap_or_else(|| name.clone());
                if functions.contains(name.as_str()) {
                    exports.functions.insert(public);
                } else if constants.contains(name.as_str()) {
                    exports.constants.insert(public);
                } else {
                    return None;
                }
            }
            ExportItem::ReExport { module_alias, item_name, rename, .. } => {
                let source_import = program.imports.iter().find(|i| &i.alias == module_alias)?;
                let source = exports_of_import(source_import, module_dir, depth + 1, tables)?;
                let public = rename.clone().unwrap_or_else(|| item_name.clone());
                if source.functions.contains(item_name) {
                    exports.functions.insert(public);
                } else if source.constants.contains(item_name) {
                    exports.constants.insert(public);
                } else {
                    return None;
                }
            }
        }
    }
    Some(exports)
}

/// The same table for one module file, for the LSP, which holds resolved
/// module paths in its document cache.
pub fn exports_of_module_file(path: &Path) -> Option<ModuleExports> {
    exports_of_file(path, 0, &mut ModuleTables::new())
}

// ── Output-parameter slots, per alias ────────────────────────────────────────
//
// The call-site mark `m::f(x<~)` is checked against the callee's signature the
// same way a bare `f(x<~)` is (REFERENCE.md L36). This is a table beside the
// arity one rather than a wider value type: `ModuleArities` is read in six
// places across three crates and mirrored in `zymbol.js`, and none of them has
// anything to say about output parameters.

/// Which parameter slots of each exported function are `<~` outputs.
pub type ModuleOutSlots = HashMap<String, Vec<usize>>;

/// The same, per import alias.
pub type AliasOutSlots = HashMap<String, ModuleOutSlots>;

/// Build the output-slot table for every import in `program`.
///
/// A `std/` module contributes nothing: the standard library declares no output
/// parameter. A module that cannot be resolved or parsed is simply absent, and
/// its calls go unchecked rather than guessed at — the same rule the arity check
/// already follows.
pub fn module_out_slots(imports: &[ImportStmt], base_dir: &Path) -> AliasOutSlots {
    ModuleTables::new().out_slots(imports, base_dir)
}

/// The exported functions of one module file that take output parameters.
fn out_slots_of_file(path: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleOutSlots> {
    let key = (path.to_path_buf(), depth);
    if let Some(known) = tables.out_slots.get(&key) {
        return known.clone();
    }
    let slots = out_slots_of_file_uncached(path, depth, tables);
    tables.out_slots.insert(key, slots.clone());
    slots
}

fn out_slots_of_file_uncached(path: &Path, depth: usize, tables: &mut ModuleTables) -> Option<ModuleOutSlots> {
    if depth > MAX_REEXPORT_DEPTH {
        return None;
    }
    let program = tables.program(path)?;
    let module_decl = program.module_decl.as_ref()?;
    let export_block = module_decl.export_block.as_ref()?;

    // Slots of everything declared in the module, exported or not — the export
    // block names them, and a rename points back to the original.
    let declared: HashMap<&str, Vec<usize>> = program
        .statements
        .iter()
        .filter_map(|stmt| match stmt {
            Statement::FunctionDecl(decl) => {
                let slots: Vec<usize> = decl.parameters.iter().enumerate()
                    .filter(|(_, p)| matches!(p.kind, zymbol_ast::ParameterKind::Output))
                    .map(|(i, _)| i)
                    .collect();
                Some((decl.name.as_str(), slots))
            }
            _ => None,
        })
        .collect();

    let module_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = ModuleOutSlots::new();
    for item in &export_block.items {
        let (public, slots) = match item {
            ExportItem::Own { name, rename, .. } => {
                (rename.as_ref().unwrap_or(name), declared.get(name.as_str()).cloned())
            }
            // The signature is the one of the module it came from. Until v0.0.13
            // these were left out, and a mark on `capa::f(x<~)` was refused as if
            // `f` declared no output parameter (GLB-180).
            ExportItem::ReExport { module_alias, item_name, rename, .. } => {
                let slots = program
                    .imports
                    .iter()
                    .find(|i| &i.alias == module_alias && !i.path.is_stdlib())
                    .and_then(|i| i.path.resolve_from(module_dir))
                    .and_then(|source| out_slots_of_file(&source, depth + 1, tables))
                    .and_then(|known| known.get(item_name.as_str()).cloned());
                (rename.as_ref().unwrap_or(item_name), slots)
            }
        };
        if let Some(slots) = slots.filter(|s| !s.is_empty()) {
            out.insert(public.clone(), slots);
        }
    }
    Some(out)
}

/// The file an import resolves to, or `None` for `std/` and unresolvable paths.
pub fn resolved_import_path(import: &ImportStmt, base_dir: &Path) -> Option<PathBuf> {
    import.path.resolve_from(base_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn imports_of(source: &str) -> Vec<ImportStmt> {
        let (tokens, _) = zymbol_lexer::Lexer::new(source, zymbol_span::FileId(0)).tokenize();
        zymbol_parser::Parser::new(tokens)
            .parse()
            .expect("test source must parse")
            .imports
    }

    fn write(dir: &Path, name: &str, source: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(source.as_bytes()).unwrap();
    }

    /// A scratch directory that cleans itself up.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "zymbol-arity-{}-{}-{:?}",
                tag,
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// GLB-142: a layer that re-exports N names of one module made both
    /// tables parse that module N times — 32 times for GO's api/english.zy,
    /// 16 ms of every `zymbol run` that imported it. Each file is parsed once.
    #[test]
    fn a_reexport_layer_parses_its_source_module_once() {
        let dir = TempDir::new("layer");
        let names: Vec<String> = (0..10).map(|i| format!("f{i}")).collect();
        let core = format!(
            "# core {{\n    #> {{ {} }}\n{}}}\n",
            names.join(", "),
            names.iter().map(|n| format!("    {n}(x) {{\n        <~ x\n    }}\n")).collect::<String>()
        );
        write(&dir.0, "core.zy", &core);
        let layer = format!(
            "# layer {{\n    <# ./core => c\n    #> {{ {} }}\n}}\n",
            names.iter().map(|n| format!("c::{n} => en_{n}")).collect::<Vec<_>>().join(", ")
        );
        write(&dir.0, "layer.zy", &layer);
        let imports = imports_of("<# ./layer => en\n");

        let parsed_core = || PARSED.with(|p| p.borrow().iter()
            .find(|(k, _)| k.ends_with("core.zy")).map(|(_, n)| *n).unwrap_or(0));

        PARSED.with(|p| p.borrow_mut().clear());
        let arities = module_arities(&imports, &dir.0);
        assert_eq!(arities["en"].len(), 10);
        assert_eq!(parsed_core(), 1, "module_arities parsed core.zy {} times for a layer re-exporting 10 of its functions", parsed_core());

        PARSED.with(|p| p.borrow_mut().clear());
        let exports = module_exports(&imports, &dir.0);
        assert_eq!(exports["en"].functions.len(), 10);
        assert_eq!(parsed_core(), 1, "module_exports parsed core.zy {} times for a layer re-exporting 10 of its functions", parsed_core());
    }

    /// GLB-143: `zymbol check` builds the three tables for the imports of
    /// every file it checks, and parsed a module once per table per importer.
    /// One `ModuleTables` for the whole check parses it once.
    #[test]
    fn one_module_tables_parses_a_shared_module_once() {
        let dir = TempDir::new("shared");
        write(&dir.0, "core.zy", "# core {\n    #> { f, g }\n    f(x) {\n        <~ x\n    }\n    g(a, b<~) {\n        b = a\n    }\n}\n");
        write(&dir.0, "a.zy", "# a {\n    <# ./core => c\n    #> { h }\n    h(x) {\n        <~ c::f(x)\n    }\n}\n");
        write(&dir.0, "b.zy", "# b {\n    <# ./core => c\n    #> { k }\n    k(x) {\n        <~ c::f(x)\n    }\n}\n");
        let parsed_core = || PARSED.with(|p| p.borrow().iter()
            .find(|(k, _)| k.ends_with("core.zy")).map(|(_, n)| *n).unwrap_or(0));

        PARSED.with(|p| p.borrow_mut().clear());
        let mut tables = ModuleTables::new();
        for importer in ["a.zy", "b.zy"] {
            let source = std::fs::read_to_string(dir.0.join(importer)).unwrap();
            let imports = imports_of(&source);
            assert_eq!(tables.arities(&imports, &dir.0)["c"].get("g"), Some(&2));
            assert_eq!(tables.out_slots(&imports, &dir.0)["c"].get("g"), Some(&vec![1]));
            assert!(tables.exports(&imports, &dir.0)["c"].functions.contains("f"));
        }
        assert_eq!(parsed_core(), 1, "two importers, three tables each: core.zy parsed {} times", parsed_core());
    }

    #[test]
    fn reads_stdlib_arities_including_variadic() {
        let table = module_arities(&imports_of("<# std/math => math\n"), Path::new("."));
        assert_eq!(table["math"].get("sqrt"), Some(&1));

        let table = module_arities(&imports_of("<# std/net => net\n"), Path::new("."));
        assert_eq!(table["net"].get("get"), Some(&-1));
    }

    #[test]
    fn reads_exported_functions_of_a_user_module() {
        let dir = TempDir::new("own");
        write(
            &dir.0,
            "lib/ui.zy",
            "# ui {\n    #> { show_error }\n\n    show_error(msg) {\n        >> msg ¶\n    }\n\n    hidden(a, b) {\n        >> a b ¶\n    }\n}\n",
        );

        let table = module_arities(&imports_of("<# ./lib/ui => ui\n"), &dir.0);
        assert_eq!(table["ui"].get("show_error"), Some(&1));
        // A private helper is not reachable through the alias.
        assert_eq!(table["ui"].get("hidden"), None);
    }

    #[test]
    fn a_rename_is_keyed_by_its_public_name() {
        let dir = TempDir::new("rename");
        write(
            &dir.0,
            "m.zy",
            "# m {\n    #> { draw => dibuja }\n\n    draw(x, y) {\n        >> x y ¶\n    }\n}\n",
        );

        let table = module_arities(&imports_of("<# ./m => m\n"), &dir.0);
        assert_eq!(table["m"].get("dibuja"), Some(&2));
        assert_eq!(table["m"].get("draw"), None);
    }

    #[test]
    fn follows_a_re_export_to_the_module_it_came_from() {
        let dir = TempDir::new("reexport");
        write(
            &dir.0,
            "capa.zy",
            "# capa {\n    #> {\n        t::width => ancho\n    }\n\n    <# std/term => t\n}\n",
        );

        let table = module_arities(&imports_of("<# ./capa => capa\n"), &dir.0);
        assert_eq!(
            table["capa"].get("ancho"),
            stdlib::module("std/term")
                .and_then(|m| m.function("width"))
                .map(|f| &f.arity)
        );
    }

    #[test]
    fn output_parameters_go_through_a_re_export() {
        let dir = TempDir::new("reexport-outs");
        write(&dir.0, "base.zy", "# base {\n    #> { f, g }\n    f(a, b<~) { b = a }\n    g(a) { <~ a }\n}\n");
        write(&dir.0, "capa.zy", "# capa {\n    #> {\n        b::f => efe\n        b::g\n    }\n    <# ./base => b\n}\n");
        write(&dir.0, "otra.zy", "# otra {\n    #> { c::efe => effe }\n    <# ./capa => c\n}\n");

        let table = module_out_slots(&imports_of("<# ./otra => o\n<# ./capa => c\n"), &dir.0);
        assert_eq!(table["o"].get("effe"), Some(&vec![1]));
        assert_eq!(table["c"].get("efe"), Some(&vec![1]));
        assert_eq!(table["c"].get("g"), None);
    }

    #[test]
    fn an_unresolvable_import_contributes_nothing() {
        let dir = TempDir::new("missing");
        let table = module_arities(&imports_of("<# ./no_existe => x\n"), &dir.0);
        assert!(table.get("x").is_none());
    }

    /// Two modules re-exporting from each other must terminate, not recurse.
    #[test]
    fn a_re_export_cycle_terminates() {
        let dir = TempDir::new("cycle");
        write(
            &dir.0,
            "a.zy",
            "# a {\n    #> {\n        b::f => f\n    }\n\n    <# ./b => b\n}\n",
        );
        write(
            &dir.0,
            "b.zy",
            "# b {\n    #> {\n        a::f => f\n    }\n\n    <# ./a => a\n}\n",
        );

        let table = module_arities(&imports_of("<# ./a => a\n"), &dir.0);
        assert_eq!(table["a"].get("f"), None);
    }
}
