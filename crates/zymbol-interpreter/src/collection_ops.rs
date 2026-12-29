//! Collection operation evaluation for Zymbol-Lang
//!
//! Handles runtime execution of all collection operators:
//! - $# (length/size)
//! - $+ (append element by value)
//! - $+[i] (insert element at position)
//! - $- (remove first occurrence by value)
//! - $-- (remove all occurrences by value)
//! - $-[i] (remove element at index)
//! - $-[i..j] (remove range of elements)
//! - $? (contains/search by value)
//! - $?? (find all indices of value)
//! - $~ (update element at index)
//! - $[ (slice with range)
//! - $> (map - transform collection)
//! - $| (filter - select elements)
//! - $< (reduce - accumulate)

use zymbol_ast::{
    CollectionAppendExpr, CollectionContainsExpr, CollectionFindAllExpr,
    CollectionInsertExpr, CollectionLengthExpr,
    CollectionRemoveAllExpr, CollectionRemoveAtExpr, CollectionRemoveRangeExpr,
    CollectionRemoveValueExpr, CollectionSliceExpr, CollectionUpdateExpr, DeepIndexExpr, Expr,
};
use crate::{Interpreter, Result, RuntimeError, Value};
use std::io::Write;
use std::rc::Rc;
use zymbol_common::{num, Items};

/// The refusal of a positional address on a dictionary, in one place.
///
/// Decision 11 of `Divergente_ES/forma/README.md` withdrew `d[2]`, and the
/// reasoning covers the whole family: in a mutable dictionary a position is not
/// a stable address, because adding a key changes what sits at each one. There
/// is no principled line between "the second key" and "the first two keys", and
/// a positional *write* — `d[2]$~ v`, `d$-[2]` — is strictly worse than a
/// positional read, since it corrupts data rather than returning the wrong one.
///
/// This is Python's position: `dict` has no indexing and no slicing. The slice
/// has no key-based replacement and does not get one — "the first two keys" is
/// not a question a dictionary should answer.
///
/// The POSITIONAL tuple keeps the whole family: there the index is the only
/// address there is, and the size is fixed.
pub(crate) fn dict_not_positional(op: &str, first_key: Option<&str>) -> String {
    let k = first_key.unwrap_or("clave");
    format!(
        "a dictionary is addressed by key, not by position: `{}` has no meaning here\nhelp: use the key — d[\"{}\"], d[\"{}\"]$~ value, d$-[\"{}\"] — because adding a key changes what sits at each position",
        op, k, k, k
    )
}

impl<W: Write> Interpreter<W> {
    /// Evaluate collection length operator: collection$#
    pub(crate) fn eval_collection_length(&mut self, op: &CollectionLengthExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;

        match collection {
            Value::Array(ref arr) => Ok(Value::Int(arr.len() as i64)),
            Value::Tuple(ref tup) => Ok(Value::Int(tup.len() as i64)),
            Value::NamedTuple(ref fields) => Ok(Value::Int(fields.len() as i64)),
            Value::String(ref s) => Ok(Value::Int(s.char_len() as i64)),
            _ => Err(RuntimeError::kinded(
                "Type",
                format!(
                    "cannot get length of {} - only arrays, tuples, and strings have length",
                    collection.type_label()
                ),
                op.span,
            )),
        }
    }

    /// Evaluate collection append operator: collection$+ element
    pub(crate) fn eval_collection_append(&mut self, op: &CollectionAppendExpr) -> Result<Value> {
        let mut collection = self.eval_expr(&op.collection)?;
        let element = self.eval_expr(&op.element)?;
        Self::append_in(&mut collection, element, op.span)?;
        Ok(collection)
    }

    /// `$+` on a collection where it is. The operands are values already: an
    /// assignment that edits its own receiver evaluates them once and comes
    /// here, instead of handing the expression back to be evaluated again
    /// (ZYTW-011). Nothing is written unless the append is valid.
    #[inline]
    pub(crate) fn append_in(collection: &mut Value, element: Value, span: zymbol_span::Span) -> Result<()> {
        match collection {
            Value::Array(arr) => {
                zymbol_common::count::make_mut(arr).push(element);
                Ok(())
            }
            Value::Tuple(tup) => {
                zymbol_common::count::make_mut(tup).push(element);
                Ok(())
            }
            Value::NamedTuple(_) => Err(RuntimeError::kinded(
                "Type",
                "$+ is not supported on named tuples — no field name available".to_string(),
                span,
            )),
            Value::String(s) => {
                match element {
                    Value::Char(c) => s.push_str(c.encode_utf8(&mut [0u8; 4])),
                    Value::String(ref suffix) => s.push_str(suffix),
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("$+ on string requires char or string element, got {}", element.type_label()),
                        span,
                    )),
                }
                Ok(())
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!(
                    "cannot append to {} - only arrays, tuples, and strings support $+",
                    collection.type_label()
                ),
                span,
            )),
        }
    }

    /// Evaluate collection remove at operator: collection$-[index]
    pub(crate) fn eval_collection_remove(&mut self, op: &CollectionRemoveAtExpr) -> Result<Value> {
        let mut collection = self.eval_expr(&op.collection)?;
        let index_value = self.eval_expr(&op.index)?;
        Self::remove_at_in(&mut collection, index_value, op.span)?;
        Ok(collection)
    }

    /// `$-[i]` on a collection where it is — see `append_in`. Every check
    /// comes before the removal.
    #[inline]
    pub(crate) fn remove_at_in(collection: &mut Value, index_value: Value, span: zymbol_span::Span) -> Result<()> {
        // In a dictionary the ADDRESS is the key, so `$-[…]` — which already
        // means "remove by address" for the array (`arr$-[1]`, by position) — is
        // the same operator with the same sense (decision 9). That leaves
        // `$- value` free to keep meaning "by value" in both collections.
        if let (Value::NamedTuple(fields), Value::String(key)) =
            (&mut *collection, &index_value)
        {
            // By hash, and `shift_remove` so the rest keep their order (GLB-132).
            match fields.get_index_of(key.as_str()) {
                Some(i) => { zymbol_common::count::make_mut_dict(fields).shift_remove_index(i); }
                None => {
                    let available: Vec<String> = fields.keys().cloned().collect();
                    return Err(RuntimeError::kinded(
                        "Key",
                        crate::variables::missing_key_msg(key, &available),
                        span,
                    ));
                }
            }
            return Ok(());
        }

        if let (Value::NamedTuple(fields), Value::Int(_)) = (&*collection, &index_value) {
            return Err(RuntimeError::kinded(
                "Type",
                dict_not_positional("d$-[n]", fields.first().map(|(k, _)| k.as_str())),
                span,
            ));
        }

        // Extract index as integer
        let index = match index_value {
            Value::Int(n) => n,
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!("remove index must be an integer, got {}", index_value.type_label()),
                    span,
                ))
            }
        };

        match collection {
            Value::Array(arr) => {
                let len = arr.len();
                let i = if index == 0 {
                    return Err(RuntimeError::Generic {
                        message: "index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)".to_string(),
                        span: span,
                    });
                } else if index < 0 {
                    len as i64 + index
                } else {
                    index - 1
                };
                if i < 0 || i as usize >= len {
                    return Err(RuntimeError::Generic {
                        message: format!("index out of bounds: index {} for array of length {}", index, len),
                        span: span,
                    });
                }
                zymbol_common::count::make_mut(arr).remove(i as usize);
                Ok(())
            }
            Value::Tuple(tup) => {
                let len = tup.len();
                let i = if index == 0 {
                    return Err(RuntimeError::Generic {
                        message: "index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)".to_string(),
                        span: span,
                    });
                } else if index < 0 {
                    len as i64 + index
                } else {
                    index - 1
                };
                if i < 0 || i as usize >= len {
                    return Err(RuntimeError::Generic {
                        message: format!("index out of bounds: index {} for tuple of length {}", index, len),
                        span: span,
                    });
                }
                zymbol_common::count::make_mut(tup).remove(i as usize);
                Ok(())
            }
            Value::NamedTuple(fields) => {
                let len = fields.len();
                let i = if index == 0 {
                    return Err(RuntimeError::Generic {
                        message: "index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)".to_string(),
                        span: span,
                    });
                } else if index < 0 {
                    len as i64 + index
                } else {
                    index - 1
                };
                if i < 0 || i as usize >= len {
                    return Err(RuntimeError::Generic {
                        message: format!("index out of bounds: index {} for named tuple of length {}", index, len),
                        span: span,
                    });
                }
                zymbol_common::count::make_mut_dict(fields).shift_remove_index(i as usize);
                Ok(())
            }
            Value::String(s) => {
                let len = s.char_len();
                let i = if index == 0 {
                    return Err(RuntimeError::Generic {
                        message: "index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)".to_string(),
                        span: span,
                    });
                } else if index < 0 {
                    len as i64 + index
                } else {
                    index - 1
                };
                if i < 0 || i as usize >= len {
                    return Err(RuntimeError::Generic {
                        message: format!("index out of bounds: index {} for string of length {}", index, len),
                        span: span,
                    });
                }
                s.remove_chars(i as usize, i as usize + 1);
                Ok(())
            }
            other => Err(RuntimeError::kinded(
                "Type",
                format!(
                    "cannot remove from {} - only arrays, tuples, and strings support $-[i]",
                    other.type_label()
                ),
                span,
            )),
        }
    }

    /// Evaluate collection contains operator: collection$? element
    pub(crate) fn eval_collection_contains(&mut self, op: &CollectionContainsExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let element = self.eval_expr(&op.element)?;

        match collection {
            Value::Array(ref arr) => {
                // Check if element exists in array using value equality
                let found = arr.iter().any(|item| self.values_equal(item, &element));
                Ok(Value::Bool(found))
            }
            Value::Tuple(ref tup) => {
                // Check if element exists in tuple using value equality
                let found = tup.iter().any(|item| self.values_equal(item, &element));
                Ok(Value::Bool(found))
            }
            // On a DICTIONARY the question is about the KEY, which is what `in`
            // asks in Python and in JS. Decision 10 makes reading an absent key
            // an error, so this is what lets a dictionary built piece by piece be
            // consulted at all — without it there is no way to ask before
            // reading. Asking about a value is a different operation and would
            // need its own sign.
            Value::NamedTuple(ref fields) => {
                let key = match &element {
                    Value::String(s) => s.clone(),
                    other => return Err(RuntimeError::kinded(
                        "Type",
                        format!(
                            "a dictionary is asked about a key, so `$?` needs a String, got {}",
                            other.type_label()
                        ),
                        op.span,
                    )),
                };
                Ok(Value::Bool(fields.contains_key(key.as_str())))
            }
            Value::String(ref s) => {
                // Check if string contains character or substring
                match element {
                    Value::Char(c) => {
                        // Search for character in string
                        let found = s.contains(c);
                        Ok(Value::Bool(found))
                    }
                    Value::String(ref substring) => {
                        // Search for substring in string
                        let found = s.contains(substring.as_str());
                        Ok(Value::Bool(found))
                    }
                    _ => Err(RuntimeError::kinded(
                        "Type",
                        format!(
                            "string contains only supports char or string search, got {}",
                            element.type_label()
                        ),
                        op.span,
                    )),
                }
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!(
                    "cannot search {} - only arrays, tuples, and strings support contains",
                    collection.type_label()
                ),
                op.span,
            )),
        }
    }

    /// The steps of `m[i>j>…]`, left to right. A step is an ordinary
    /// expression, and its VALUE says how to address: Int → position, String →
    /// dictionary key. Same rule as `d[clave]`, one level down.
    pub(crate) fn eval_nav_steps(&mut self, di: &DeepIndexExpr, span: zymbol_span::Span) -> Result<Vec<Value>> {
        let mut indices: Vec<Value> = Vec::with_capacity(di.path.steps.len());
        for step in &di.path.steps {
            match self.eval_expr(&step.index)? {
                v @ (Value::Int(_) | Value::String(_)) => indices.push(v),
                other => return Err(RuntimeError::kinded(
                    "Type",
                    format!(
                        "a navigation step is a position (Int) or a dictionary key (String), got {}",
                        other.type_label()
                    ),
                    span,
                )),
            }
        }
        Ok(indices)
    }

    /// `m[i>j>…]$~ v` on `m` where it lives — the receiver of the statement,
    /// handed over by `assign_update` (GLB-140). The path is checked first,
    /// reading and copying nothing; a path of arrays, tuples and dictionaries
    /// whose every step is there is then written level by level, each level
    /// copied only if somebody else holds it. Anything else — a text on the
    /// way, a step that is not there, a position into a dictionary — goes the
    /// way it always went, `deep_update_value` on a copy, so it fails with the
    /// same words, and a refusal leaves `col` as it was.
    ///
    /// It used to go that way every time: the receiver was read as a second
    /// owner of its `Rc`, and every edit copied the outer collection whole.
    pub(crate) fn deep_update_in(
        col: &mut Value,
        indices: &[Value],
        new_val: Value,
        span: zymbol_span::Span,
    ) -> Result<()> {
        let Some((last, inner)) = indices.split_last() else {
            *col = new_val;
            return Ok(());
        };
        if !deep_path_in_place(col, inner, last) {
            let updated = deep_update_value(col.clone(), indices, new_val, span)?;
            *col = updated;
            return Ok(());
        }
        let mut at = col;
        for step in inner {
            at = match (at, step) {
                (Value::Array(arr), Value::Int(n)) => {
                    let i = position(*n, arr.len()).expect("checked by deep_path_in_place");
                    &mut zymbol_common::count::make_mut(arr)[i]
                }
                (Value::Tuple(tup), Value::Int(n)) => {
                    let i = position(*n, tup.len()).expect("checked by deep_path_in_place");
                    &mut zymbol_common::count::make_mut(tup)[i]
                }
                (Value::NamedTuple(fields), Value::String(key)) => zymbol_common::count::make_mut_dict(fields)
                    .get_mut(key.as_str())
                    .expect("checked by deep_path_in_place"),
                _ => unreachable!("deep_path_in_place checked every step"),
            };
        }
        match (at, last) {
            (Value::Array(arr), Value::Int(n)) => {
                let i = position(*n, arr.len()).expect("checked by deep_path_in_place");
                zymbol_common::count::make_mut(arr)[i] = new_val;
            }
            (Value::Tuple(tup), Value::Int(n)) => {
                let i = position(*n, tup.len()).expect("checked by deep_path_in_place");
                zymbol_common::count::make_mut(tup)[i] = new_val;
            }
            // A key that is not there is added, as `set_at_step` does.
            (Value::NamedTuple(fields), Value::String(key)) => {
                let m = zymbol_common::count::make_mut_dict(fields);
                match m.get_mut(key.as_str()) {
                    Some(f) => *f = new_val,
                    None => { m.insert(key.to_string(), new_val); }
                }
            }
            _ => unreachable!("deep_path_in_place checked the last step"),
        }
        Ok(())
    }

    /// Evaluate collection update operator: collection[index]$~ value
    pub(crate) fn eval_collection_update(&mut self, op: &CollectionUpdateExpr) -> Result<Value> {
        // Deep update path: arr[i>j>k]$~ val
        if let Expr::DeepIndex(di) = op.target.unwrap_group() {
            if di.path.steps.iter().any(|step| step.range_end.is_some()) {
                return Err(RuntimeError::Generic {
                    message: "deep update ($~) does not support ranges in the path".to_string(),
                    span: op.span,
                });
            }
            // Left to right: the root, then the steps, then the value — the
            // order `arr[i]$~ v` has below. The root was read after the steps,
            // so a step that wrote it had its write edited instead of
            // overwritten (GLB-115).
            let root = self.eval_expr(&di.array)?;
            let indices = self.eval_nav_steps(di, op.span)?;
            let new_val = self.eval_expr(&op.value)?;
            return deep_update_value(root, &indices, new_val, op.span);
        }

        // Single-level update path: arr[i]$~ val, d["k"]$~ val, or d.k$~ val.
        //
        // The dot is the same access as the bracket with a literal key — it is
        // how COLLECTIONS.md spells reading a key that is an identifier — so it
        // resolves to the very same String index and every rule below applies
        // unchanged. Evaluation order is receiver, then index, then value, as
        // it already was.
        let (collection, index_value) = match op.target.unwrap_group() {
            Expr::Index(idx) => {
                let c = self.eval_expr(&idx.array)?;
                let i = self.eval_expr(&idx.index)?;
                (c, i)
            }
            Expr::MemberAccess(ma) if !ma.is_module_access => {
                let c = self.eval_expr(&ma.object)?;
                (c, Value::String(ma.field.clone().into()))
            }
            _ => {
                return Err(RuntimeError::Generic {
                    message: "update operator ($~) requires a place to write like arr[i]$~ val, arr[i>j]$~ val or d.key$~ val"
                        .to_string(),
                    span: op.span,
                });
            }
        };
        let new_value = self.eval_expr(&op.value)?;
        let mut collection = collection;
        Self::update_in(&mut collection, index_value, new_value, op.span)?;
        Ok(collection)
    }

    /// `[i]$~ v` on a collection where it is — see `append_in`. The index and
    /// the value are checked before anything is written.
    #[inline]
    pub(crate) fn update_in(
        collection: &mut Value,
        index_value: Value,
        new_value: Value,
        span: zymbol_span::Span,
    ) -> Result<()> {
        // Resolve 1-based or negative integer index to a 0-based usize.
        // `container` names the thing that was too short, and the index-0 text
        // carries the same parenthetical every other site carries: this local
        // copy said "collection" and dropped the hint, so `a[0]$~ v` and `a[0]`
        // answered differently in the same engine.
        let resolve_int = |index: i64, len: usize, span: zymbol_span::Span, container: &str| -> Result<usize> {
            if index == 0 {
                return Err(RuntimeError::Generic {
                    message: "index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)".to_string(),
                    span,
                });
            }
            let i = if index < 0 { len as i64 + index } else { index - 1 };
            if i < 0 || i as usize >= len {
                return Err(RuntimeError::Generic {
                    message: format!("{} index out of bounds: index {} for {} of length {}", container, index, container, len),
                    span,
                });
            }
            Ok(i as usize)
        };

        match collection {
            Value::Array(arr) => {
                let index = match index_value {
                    Value::Int(n) => n,
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("array update index must be an integer, got {}", index_value.type_label()),
                        span,
                    )),
                };
                let len = arr.len();
                let i = resolve_int(index, len, span, "array")?;
                zymbol_common::count::make_mut(arr)[i] = new_value;
                Ok(())
            }
            Value::Tuple(tup) => {
                let index = match index_value {
                    Value::Int(n) => n,
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("tuple update index must be an integer, got {}", index_value.type_label()),
                        span,
                    )),
                };
                let len = tup.len();
                let i = if index == 0 {
                    return Err(RuntimeError::Generic {
                        message: "index 0 is invalid — Zymbol uses 1-based indexing".to_string(),
                        span: span,
                    });
                } else if index < 0 {
                    let i = len as i64 + index;
                    if i < 0 || i as usize >= len {
                        return Err(RuntimeError::Generic {
                            message: format!("index out of bounds: index {} for tuple of length {}", index, len),
                            span: span,
                        });
                    }
                    i as usize
                } else {
                    let i = (index - 1) as usize;
                    if i >= len {
                        return Err(RuntimeError::Generic {
                            message: format!("index out of bounds: index {} for tuple of length {}", index, len),
                            span: span,
                        });
                    }
                    i
                };
                // Create a new tuple with the value updated (immutability)
                zymbol_common::count::make_mut(tup)[i] = new_value;
                Ok(())
            }
            // A string IS an array of characters, and is addressed like one
            // (decided 2026-09-22): `s[1]$~ "z"` writes at position 1, exactly
            // as it does on an array. Only a char or a string may be written —
            // the same rule `$+ on string requires char or string element`
            // already states, and the reason collections are STRICT (GLB-046).
            Value::String(st) => {
                let index = match index_value {
                    Value::Int(n) => n,
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("string update index must be an integer, got {}", index_value.type_label()),
                        span,
                    )),
                };
                let piece = match &new_value {
                    Value::Char(c) => c.to_string(),
                    Value::String(s2) => s2.to_string(),
                    other => return Err(RuntimeError::kinded(
                        "Type",
                        format!("$~ on string requires char or string value, got {}", other.type_label()),
                        span,
                    )),
                };
                let i = resolve_int(index, st.char_len(), span, "string")?;
                // One character for one of the same width is written where the
                // text is, when nothing else holds it (B-2): a byte loop over a
                // buffer was quadratic, copying the whole text for each byte.
                let mut one = piece.chars();
                if let (Some(c), None) = (one.next(), one.next()) {
                    if st.set_char_in_place(i, c) {
                        return Ok(());
                    }
                }
                // A multi-character value takes the place of the one character,
                // the way replacing an element of an array puts one value where
                // one value was — the element just happens to be longer.
                let (from, to) = (st.char_byte(i), st.char_byte(i + 1));
                st.edit().replace_range(from..to, &piece);
                Ok(())
            }
            Value::NamedTuple(fields) => {
                match index_value {
                    // A positional WRITE is strictly worse than a positional
                    // read: it corrupts data rather than returning the wrong
                    // value. `d[2]$~ v` is exactly the failure decision 11
                    // describes — adding a key changes what sits at each
                    // position — applied to a mutation.
                    Value::Int(_) => Err(RuntimeError::kinded(
                        "Type",
                        dict_not_positional(
                            "d[n]$~ value",
                            fields.first().map(|(k, _)| k.as_str()),
                        ),
                        span,
                    )),
                    Value::String(name) => {
                        // By hash (GLB-132): a key that is there keeps its place.
                        if let Some(field_value) = zymbol_common::count::make_mut_dict(fields).get_mut(name.as_str()) {
                            *field_value = new_value;
                            return Ok(());
                        }
                        // A key that is not there gets ADDED — `forma/diccionarios.zy`
                        // § 3, and it is what `d[k] = v` does in Python.
                        //
                        // Note the contrast with the array, where decision 13
                        // makes `arr[7]$~ v` fail on an absent element. The two
                        // are not inconsistent: an array is addressed by
                        // POSITION, so writing past the end would leave a hole,
                        // and JavaScript's `<3 empty items>` is what that looks
                        // like. A dictionary is addressed by KEY and has no
                        // holes to leave.
                        //
                        // Without this, a JSON built piece by piece — the normal
                        // case — could not be built at all.
                        zymbol_common::count::make_mut_dict(fields).insert(name.to_string(), new_value);
                        Ok(())
                    }
                    // Any other kind of index is the same mistake, told in the
                    // same words as the VM and zyjs tell it (P4-3, decided
                    // 2026-09-26): it said "named tuple update index must be…".
                    _ => Err(RuntimeError::kinded(
                        "Type",
                        dict_not_positional(
                            "d[n]$~ value",
                            fields.first().map(|(k, _)| k.as_str()),
                        ),
                        span,
                    )),
                }
            }
            other => Err(RuntimeError::kinded(
                "Type",
                format!(
                    "$~ writes into a collection, and this is {}\nhelp: use a[1]$~ v on an array or tuple, d[\"key\"]$~ v on a #(…)",
                    other.type_label()
                ),
                span,
            )),
        }
    }

    /// Evaluate collection slice operator: collection$[start..end]
    pub(crate) fn eval_collection_slice(&mut self, op: &CollectionSliceExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;

        // Determine collection length for bounds checking
        let length = match &collection {
            Value::Array(arr) => arr.len(),
            Value::Tuple(tup) => tup.len(),
            Value::NamedTuple(fields) => fields.len(),
            Value::String(s) => s.char_len(),
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!(
                        "cannot slice {} - only arrays, tuples, named tuples, and strings support slice",
                        collection.type_label()
                    ),
                    op.span,
                ));
            }
        };

        // Evaluate start index (default to 0 if None)
        let start = if let Some(ref start_expr) = op.start {
            let start_value = self.eval_expr(start_expr)?;
            match start_value {
                Value::Int(n) => n,
                _ => {
                    return Err(RuntimeError::kinded(
                        "Type",
                        format!("slice start must be an integer, got {}", start_value.type_label()),
                        op.span,
                    ))
                }
            }
        } else {
            0
        };

        // Evaluate end index (default to length if None)
        let raw_end = if let Some(ref end_expr) = op.end {
            let end_value = self.eval_expr(end_expr)?;
            match end_value {
                Value::Int(n) => n,
                _ => {
                    return Err(RuntimeError::kinded(
                        "Type",
                        // The count form names its count: `$[2:2.0]` has no
                        // end in it (GLB-129, the rule GLB-047 gave `$-[i:n]`).
                        if op.count_based {
                            format!("slice count must be an integer, got {}", end_value.type_label())
                        } else {
                            format!("slice end must be an integer, got {}", end_value.type_label())
                        },
                        op.span,
                    ))
                }
            }
        } else {
            length as i64
        };

        // What the reader WROTE, kept for the diagnostics below: `start` becomes a
        // 0-based offset two lines down and `end` stays 1-based-inclusive, so a
        // message built from them told whoever wrote `$[3..1]` that "start (2)
        // cannot be greater than end (1)" — two numbers that are not in their
        // program, and a relation about the wrong values (GLB-047).
        let (written_start, written_end) = (start, raw_end);

        // A count never reverses, and a negative one is refused as what it is
        // — before the bounds, as the VM's `count_span` does. It used to fall
        // through to "slice start (2) cannot be greater than end (-1)", a
        // relation about an end nobody wrote, in no family (GLB-129).
        if op.count_based && raw_end < 0 {
            return Err(RuntimeError::kinded(
                "Index",
                format!("slice count must be non-negative, got {}", raw_end),
                op.span,
            ));
        }

        // Normalize indices (1-based: positive i maps to internal i-1; 0 = default start)
        let start = if start == 0 {
            // None/default: maps to 0-based start (first element)
            0
        } else if start < 0 {
            length as i64 + start
        } else {
            start - 1  // 1-based to 0-based
        };
        let raw_end = if !op.count_based {
            if raw_end < 0 {
                length as i64 + raw_end + 1  // 1-based inclusive negative → 0-based exclusive
            } else {
                raw_end  // 1-based inclusive positive = 0-based exclusive (no change)
            }
        } else {
            raw_end  // count_based: count is unchanged, start was already normalized
        };

        // count_based: end field holds count → actual_end = start + count
        let end = if op.count_based { start.saturating_add(raw_end) } else { raw_end };

        // Validate indices
        if start < 0 || end < 0 || start > length as i64 || end > length as i64 {
            return Err(RuntimeError::Generic {
                // Spelled as the reader spelled it: a count is `[i:n]`
                // (GLB-129, GLB-047's rule on the form it had not reached).
                message: if op.count_based {
                    format!(
                        "slice indices out of bounds: [{}:{}] for collection of length {}",
                        written_start, written_end, length
                    )
                } else {
                    format!(
                        "slice indices out of bounds: [{}..{}] for collection of length {}",
                        written_start, written_end, length
                    )
                },
                span: op.span,
            });
        }

        // D3: a slice written from a higher position to a lower one BUILDS, by
        // reversing — `a$[3..1]` is positions 3, 2 and 1 in that order. It is
        // the only way the language has to reverse: `$^-` SORTS descending,
        // which is a different question.
        //
        // Only the direction is read this way. A bound outside the collection
        // is still refused above, and a count (`$[i:n]`) never reverses: a
        // count of 0 is an empty slice and a negative one is refused.
        // The direction is read from what was WRITTEN, not from the offsets:
        // `a$[2..1]` normalizes to start == end, which is indistinguishable
        // from an empty ascending slice, and it is a descending one.
        let lo_pos = if written_start == 0 { 1 }
            else if written_start < 0 { length as i64 + written_start + 1 }
            else { written_start };
        let hi_pos = if written_end < 0 { length as i64 + written_end + 1 } else { written_end };
        if lo_pos > hi_pos && !op.count_based && hi_pos >= 1 && lo_pos <= length as i64 {
            let take = |v: &[Value]| -> Vec<Value> {
                (hi_pos..=lo_pos).rev().map(|p| v[(p - 1) as usize].clone()).collect()
            };
            return match collection {
                Value::Array(arr) => Ok(Value::array(take(&arr))),
                Value::Tuple(tup) => Ok(Value::tuple(take(&tup))),
                // Positions `lo_pos` down to `hi_pos`: the range read backwards,
                // borrowed — never the whole text copied to cut it (GLB-130).
                Value::String(st) => Ok(Value::String(
                    st.char_range((hi_pos - 1) as usize, lo_pos as usize)
                        .chars()
                        .rev()
                        .collect::<String>().into(),
                )),
                Value::NamedTuple(fields) => Err(RuntimeError::kinded(
                    "Type",
                    dict_not_positional("d$[a..b]", fields.first().map(|(k, _)| k.as_str())),
                    op.span,
                )),
                other => Err(RuntimeError::kinded(
                    "Type",
                    format!(
                        "cannot slice {} - only arrays, tuples, named tuples, and strings support slice",
                        other.type_label()
                    ),
                    op.span,
                )),
            };
        }

        // A count never reverses: `$[i:n]` with a negative count is refused
        // where it is read, and 0 is the empty slice.
        if start > end {
            return Err(RuntimeError::Generic {
                message: format!(
                    "slice start ({}) cannot be greater than end ({})",
                    written_start, written_end
                ),
                span: op.span,
            });
        }

        // Create the slice (immutable)
        match collection {
            Value::Array(arr) => {
                let slice = arr[(start as usize)..(end as usize)].to_vec();
                Ok(Value::array(slice))
            }
            Value::Tuple(tup) => {
                let slice = tup[(start as usize)..(end as usize)].to_vec();
                Ok(Value::tuple(slice))
            }
            // No key-based replacement, and it does not get one: "the first
            // two keys" is not a question a dictionary should answer, which is
            // why Python's `dict` has no slicing either.
            Value::NamedTuple(fields) => Err(RuntimeError::kinded(
                "Type",
                dict_not_positional("d$[a..b]", fields.first().map(|(k, _)| k.as_str())),
                op.span,
            )),
            // The piece, borrowed and then copied — not the whole text into a
            // `Vec<char>` first, which made a slice cost what the text was
            // long (GLB-130), and found from the nearest crumb (GLB-139).
            Value::String(s) => Ok(Value::String(
                s.char_range(start as usize, end as usize).into(),
            )),
            _ => unreachable!(), // Already checked above
        }
    }

    /// Evaluate collection map: collection$> (x -> x * 2)
    pub(crate) fn eval_collection_map(&mut self, op: &zymbol_ast::CollectionMapExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let lambda = self.eval_expr(&op.lambda)?;

        let func = match lambda {
            Value::Function(f) => f,
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    "map requires lambda function".to_string(),
                    op.span,
                ));
            }
        };

        let items = match Self::hof_items(&collection) {
            Some(v) => v,
            None => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!(
                        "map requires array, tuple, string or dictionary, got {}",
                        collection.type_label()
                    ),
                    op.span,
                ))
            }
        };

        let mut result = Vec::new();
        for element in items {
            let transformed = self.eval_lambda_call(func.clone(), vec![element], &op.span)?;
            result.push(transformed);
        }
        Ok(Self::hof_rebuild(&collection, result))
    }

    /// Evaluate collection filter: collection$| (x -> x > 0)
    /// What a higher-order operator walks, and how the result is put back.
    ///
    /// The rule is the loop's rule: what `@ e:v` hands over is what
    /// `v$> (e -> …)` transforms. That makes one sentence cover all four
    /// collections instead of a list — and it is why a DICTIONARY yields its
    /// KEYS here, exactly as it does in `@ k:d` (decision 8).
    fn hof_items(collection: &Value) -> Option<Vec<Value>> {
        match collection {
            Value::Array(arr) => Some(arr.to_vec()),
            Value::Tuple(tup) => Some(tup.to_vec()),
            Value::String(s) => Some(s.chars().map(Value::Char).collect()),
            Value::NamedTuple(fields) => {
                Some(fields.iter().map(|(k, _)| Value::String(k.clone().into())).collect())
            }
            _ => None,
        }
    }

    /// Rebuild the shape the elements came from. A dictionary walked by key has
    /// no shape to go back into, so it answers an array — the keys are a list
    /// once they are out.
    fn hof_rebuild(original: &Value, items: Vec<Value>) -> Value {
        match original {
            Value::Tuple(_) => Value::tuple(items),
            Value::String(_) => {
                if items.iter().all(|v| matches!(v, Value::Char(_) | Value::String(_))) {
                    let mut out = String::new();
                    for v in &items {
                        match v {
                            Value::Char(c) => out.push(*c),
                            Value::String(s) => out.push_str(s),
                            _ => unreachable!(),
                        }
                    }
                    Value::String(out.into())
                } else {
                    // A lambda that turns characters into something else has
                    // left the string behind; the honest shape is an array.
                    Value::array(items)
                }
            }
            _ => Value::array(items),
        }
    }

    pub(crate) fn eval_collection_filter(&mut self, op: &zymbol_ast::CollectionFilterExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let lambda = self.eval_expr(&op.lambda)?;

        let func = match lambda {
            Value::Function(f) => f,
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    "filter requires lambda function".to_string(),
                    op.span,
                ));
            }
        };

        let items = match Self::hof_items(&collection) {
            Some(v) => v,
            None => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!(
                        "filter requires array, tuple, string or dictionary, got {}",
                        collection.type_label()
                    ),
                    op.span,
                ))
            }
        };

        let mut result = Vec::new();
        for element in items {
            let keep = self.eval_lambda_call(func.clone(), vec![element.clone()], &op.span)?;
            match keep {
                Value::Bool(true) => result.push(element),
                Value::Bool(false) => {}
                _ => {
                    return Err(RuntimeError::kinded(
                        "Type",
                        format!("filter lambda must return boolean, got {}", keep.type_label()),
                        op.span,
                    ));
                }
            }
        }
        Ok(Self::hof_rebuild(&collection, result))
    }

    /// Evaluate collection reduce: collection$< (0, (acc, x) -> acc + x)
    pub(crate) fn eval_collection_reduce(&mut self, op: &zymbol_ast::CollectionReduceExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let initial = self.eval_expr(&op.initial)?;
        let lambda = self.eval_expr(&op.lambda)?;

        let func = match lambda {
            Value::Function(f) => f,
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    "reduce requires lambda function".to_string(),
                    op.span,
                ));
            }
        };

        // Validate lambda has 2 parameters
        if func.params.len() != 2 {
            return Err(RuntimeError::Generic {
                message: format!(
                    "reduce lambda requires 2 parameters (accumulator, element), got {}",
                    func.params.len()
                ),
                span: op.span,
            });
        }

        let items = match Self::hof_items(&collection) {
            Some(v) => v,
            None => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!(
                        "reduce requires array, tuple, string or dictionary, got {}",
                        collection.type_label()
                    ),
                    op.span,
                ))
            }
        };

        let mut accumulator = initial;
        for element in items {
            accumulator =
                self.eval_lambda_call(func.clone(), vec![accumulator, element], &op.span)?;
        }
        Ok(accumulator)
    }

    /// Evaluate collection sort: collection$^+ or collection$^-
    /// Natural order for numbers/strings; custom comparator (a, b) -> Bool for named tuples.
    /// Ask a `$^` comparator whether `a` goes before `b`. It answers a Bool;
    /// anything else is a `##Type` (GLB-024 — no truthiness stands in for one).
    fn sort_comparator_says(
        &mut self,
        func: &Box<crate::FunctionValue>,
        a: Value,
        b: Value,
        span: zymbol_span::Span,
    ) -> Result<bool> {
        match self.eval_lambda_call(func.clone(), vec![a, b], &span)? {
            Value::Bool(b) => Ok(b),
            other => Err(RuntimeError::kinded(
                "Type",
                format!("sort comparator must return a Bool, got {}", other.type_ident()),
                span,
            )),
        }
    }

    /// Rule B for one comparison of a merge: the left element goes first unless
    /// the comparator says it does not AND says the right one does (GLB-073).
    fn sort_takes_left(
        &mut self,
        func: &Box<crate::FunctionValue>,
        left: &Value,
        right: &Value,
        span: zymbol_span::Span,
    ) -> Result<bool> {
        if self.sort_comparator_says(func, left.clone(), right.clone(), span)? {
            return Ok(true);
        }
        Ok(!self.sort_comparator_says(func, right.clone(), left.clone(), span)?)
    }

    pub(crate) fn eval_collection_sort(&mut self, op: &zymbol_ast::CollectionSortExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;

        match collection {
            Value::Array(arr) => {
                let mut items = arr.clone();

                if let Some(ref cmp_expr) = op.comparator {
                    // Custom comparator: (a, b) -> Bool
                    let lambda = self.eval_expr(cmp_expr)?;
                    let func = match lambda {
                        Value::Function(f) => f,
                        _ => return Err(RuntimeError::Generic {
                            message: "sort comparator must be a lambda (a, b) -> Bool".to_string(),
                            span: op.span,
                        }),
                    };
                    // Bottom-up merge sort, the same in the three engines call for
                    // call (GLB-108, decided 2026-10-09): runs of width 1, 2, 4, …,
                    // merged left to right. It was a bubble sort that visited every
                    // pair — quadratic even on sorted input.
                    //
                    // Stable by rule B (GLB-073, decided 2026-10-03): the left
                    // element is taken unless it does NOT go before the right one
                    // AND the right one goes before it. A strict comparator
                    // (`a < b`) answers #0 both ways on a tie, so ties keep their
                    // input order; a non-strict one (`a <= b`) never asks twice.
                    let mut src: Vec<Value> = items.to_vec();
                    let n = src.len();
                    let mut dst: Vec<Value> = Vec::with_capacity(n);
                    let mut width = 1;
                    while width < n {
                        dst.clear();
                        let mut lo = 0;
                        while lo < n {
                            let mid = (lo + width).min(n);
                            let hi = (lo + 2 * width).min(n);
                            let (mut i, mut j) = (lo, mid);
                            while i < mid && j < hi {
                                if self.sort_takes_left(&func, &src[i], &src[j], op.span)? {
                                    dst.push(src[i].clone());
                                    i += 1;
                                } else {
                                    dst.push(src[j].clone());
                                    j += 1;
                                }
                            }
                            dst.extend_from_slice(&src[i..mid]);
                            dst.extend_from_slice(&src[j..hi]);
                            lo = hi;
                        }
                        std::mem::swap(&mut src, &mut dst);
                        width *= 2;
                    }
                    items = Rc::new(Items::from(src));
                } else {
                    // Natural order — refused, before anything moves, when two
                    // elements have none between them (D-08).
                    if let Some((a, b)) = natural_unordered(&items) {
                        return Err(RuntimeError::kinded(
                            "Type",
                            format!(
                                "{} cannot order {} and {}\nhelp: give the order with a comparator: $^ (a, b -> …)",
                                if op.ascending { "$^+" } else { "$^-" },
                                a.type_ident(),
                                b.type_ident()
                            ),
                            op.span,
                        ));
                    }
                    zymbol_common::count::make_mut(&mut items).sort_by(|a, b| {
                        natural_cmp(a, b).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    if !op.ascending {
                        zymbol_common::count::make_mut(&mut items).reverse();
                    }
                }

                Ok(Value::Array(items))
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!("sort requires an array, got {}", collection.type_label()),
                op.span,
            )),
        }
    }

    /// Evaluate collection insert operator: collection$+[index] element
    pub(crate) fn eval_collection_insert(&mut self, op: &CollectionInsertExpr) -> Result<Value> {
        let mut collection = self.eval_expr(&op.collection)?;
        let index_val = self.eval_expr(&op.index)?;
        let element = self.eval_expr(&op.element)?;
        Self::insert_in(&mut collection, index_val, element, op.span)?;
        Ok(collection)
    }

    /// `$+[i] v` on a collection where it is — see `append_in`. Every check
    /// comes before the insertion. An array or a tuple with one owner moves
    /// its tail by one place and copies nothing (BUG-ZYE-014: the receiver was
    /// held twice while it was edited, so every insertion copied all of it).
    pub(crate) fn insert_in(
        collection: &mut Value,
        index_val: Value,
        element: Value,
        span: zymbol_span::Span,
    ) -> Result<()> {
        let index = match index_val {
            Value::Int(n) => n,
            _ => return Err(RuntimeError::kinded(
                "Type",
                format!("$+[i] index must be an integer, got {}", index_val.type_label()),
                span,
            )),
        };
        if index <= 0 {
            return Err(RuntimeError::Generic {
                message: format!("$+[i] index must be positive (1-based, use 1 to insert at the beginning), got {}", index),
                span,
            });
        }
        let i = (index - 1) as usize;

        match collection {
            Value::Array(arr) => {
                if i > arr.len() {
                    return Err(RuntimeError::Generic {
                        message: format!("$+[{}] index out of bounds for array of length {}", index, arr.len()),
                        span,
                    });
                }
                zymbol_common::count::make_mut(arr).insert(i, element);
                Ok(())
            }
            Value::Tuple(tup) => {
                if i > tup.len() {
                    return Err(RuntimeError::Generic {
                        message: format!("$+[{}] index out of bounds for tuple of length {}", index, tup.len()),
                        span,
                    });
                }
                zymbol_common::count::make_mut(tup).insert(i, element);
                Ok(())
            }
            Value::NamedTuple(_) => Err(RuntimeError::kinded(
                "Type",
                "$+[i] is not supported on named tuples — no field name available".to_string(),
                span,
            )),
            Value::String(s) => {
                if i > s.char_len() {
                    return Err(RuntimeError::Generic {
                        message: format!("$+[{}] index out of bounds for string of length {}", index, s.char_len()),
                        span,
                    });
                }
                match element {
                    Value::Char(c) => s.insert_str(i, c.encode_utf8(&mut [0u8; 4])),
                    Value::String(ref ins) => s.insert_str(i, ins),
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("$+[i] on string requires char or string element, got {}", element.type_label()),
                        span,
                    )),
                }
                Ok(())
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!("$+[i] requires an array, tuple, or string, got {}", collection.type_label()),
                span,
            )),
        }
    }

    /// Evaluate collection remove value operator: collection$- value
    /// Removes the first occurrence of value. Silent no-op if not found.
    pub(crate) fn eval_collection_remove_value(&mut self, op: &CollectionRemoveValueExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let value = self.eval_expr(&op.value)?;

        match collection {
            Value::Array(mut arr) => {
                if let Some(pos) = arr.iter().position(|item| self.values_equal(item, &value)) {
                    zymbol_common::count::make_mut(&mut arr).remove(pos);
                }
                Ok(Value::Array(arr))
            }
            Value::Tuple(mut tup) => {
                if let Some(pos) = tup.iter().position(|item| self.values_equal(item, &value)) {
                    zymbol_common::count::make_mut(&mut tup).remove(pos);
                }
                Ok(Value::Tuple(tup))
            }
            Value::NamedTuple(mut fields) => {
                if let Some(pos) = fields.iter().position(|(_, v)| self.values_equal(v, &value)) {
                    zymbol_common::count::make_mut_dict(&mut fields).shift_remove_index(pos);
                }
                Ok(Value::NamedTuple(fields))
            }
            Value::String(s) => {
                let chars: Vec<char> = s.chars().collect();
                let result = match value {
                    Value::Char(c) => {
                        if let Some(pos) = chars.iter().position(|ch| *ch == c) {
                            let mut out = chars.clone();
                            out.remove(pos);
                            out.iter().collect()
                        } else {
                            s.clone()
                        }
                    }
                    Value::String(ref pattern) => {
                        let pattern_chars: Vec<char> = pattern.chars().collect();
                        // A pattern longer than the text is not in it: the range below
                        // saturated to `0..=0` and sliced past the end (BUG-VMJS-002).
                        if pattern_chars.is_empty() || pattern_chars.len() > chars.len() {
                            return Ok(Value::String(s));
                        }
                        for i in 0..=(chars.len() - pattern_chars.len()) {
                            if chars[i..i + pattern_chars.len()] == pattern_chars[..] {
                                let mut out = chars.clone();
                                out.drain(i..i + pattern_chars.len());
                                return Ok(Value::String(out.iter().collect()));
                            }
                        }
                        s.clone()
                    }
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("$- on string requires char or string value, got {}", value.type_label()),
                        op.span,
                    )),
                };
                Ok(Value::String(result))
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!("$- requires an array, tuple, or string, got {}", collection.type_label()),
                op.span,
            )),
        }
    }

    /// Evaluate collection remove all operator: collection$-- value
    /// Removes all occurrences of value. Silent no-op if not found.
    pub(crate) fn eval_collection_remove_all(&mut self, op: &CollectionRemoveAllExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let value = self.eval_expr(&op.value)?;

        match collection {
            Value::Array(arr) => {
                let result: Vec<Value> = crate::own_elements(arr).into_iter()
                    .filter(|item| !self.values_equal(item, &value))
                    .collect();
                Ok(Value::array(result))
            }
            Value::Tuple(tup) => {
                let result: Vec<Value> = crate::own_elements(tup).into_iter()
                    .filter(|item| !self.values_equal(item, &value))
                    .collect();
                Ok(Value::tuple(result))
            }
            Value::NamedTuple(fields) => {
                let result: zymbol_common::Dict<Value> = crate::own_fields(fields).into_iter()
                    .filter(|(_, v)| !self.values_equal(v, &value))
                    .collect();
                Ok(Value::named_tuple(result))
            }
            Value::String(s) => {
                let result = match value {
                    Value::Char(c) => s.chars().filter(|ch| *ch != c).collect(),
                    Value::String(ref pattern) => {
                        if pattern.is_empty() { return Ok(Value::String(s)); }
                        s.replace(pattern.as_str(), "")
                    }
                    _ => return Err(RuntimeError::kinded(
                        "Type",
                        format!("$-- on string requires char or string value, got {}", value.type_label()),
                        op.span,
                    )),
                };
                Ok(Value::String(result.into()))
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!("$-- requires an array, tuple, or string, got {}", collection.type_label()),
                op.span,
            )),
        }
    }

    /// Evaluate collection remove range operator: collection$-[start..end]
    pub(crate) fn eval_collection_remove_range(&mut self, op: &CollectionRemoveRangeExpr) -> Result<Value> {
        let mut collection = self.eval_expr(&op.collection)?;
        let length = Self::remove_range_length(&collection, op.span)?;
        let (start, end) = self.remove_range_bounds(op, length)?;
        Self::remove_range_in(&mut collection, start, end, op.span)?;
        Ok(collection)
    }

    /// The length `$-[a..b]` measures its bounds against, or the refusal of a
    /// receiver that has none. It comes before either bound is evaluated.
    pub(crate) fn remove_range_length(collection: &Value, span: zymbol_span::Span) -> Result<usize> {
        match collection {
            Value::Array(a) => Ok(a.len()),
            Value::Tuple(t) => Ok(t.len()),
            Value::NamedTuple(f) => Ok(f.len()),
            Value::String(s) => Ok(s.char_len()),
            _ => Err(RuntimeError::kinded(
                "Type",
                format!("$-[..] requires an array, tuple, or string, got {}", collection.type_label()),
                span,
            )),
        }
    }

    /// The bounds of `$-[a..b]` and `$-[a:n]`, 0-based and end-exclusive, each
    /// evaluated and checked in turn: a bad start is refused before the end is
    /// evaluated.
    pub(crate) fn remove_range_bounds(
        &mut self,
        op: &CollectionRemoveRangeExpr,
        length: usize,
    ) -> Result<(usize, usize)> {

        // What the reader WROTE, for the diagnostics below — see the slice above.
        let mut written_start: i64 = 1;
        let written_end: i64;

        let start = if let Some(ref s_expr) = op.start {
            match self.eval_expr(s_expr)? {
                Value::Int(n) => {
                    if n <= 0 { return Err(RuntimeError::kinded(
                        "Index",
                        format!("$-[start..] start must be positive (1-based), got {}", n),
                        op.span,
                    )); }
                    written_start = n;
                    (n - 1) as usize  // normalize 1-based to 0-based
                }
                other => return Err(RuntimeError::kinded(
                    "Type",
                    format!("$-[..] start must be an integer, got {}", other.type_label()),
                    op.span,
                )),
            }
        } else { 0 };

        let raw_end = if let Some(ref e_expr) = op.end {
            match self.eval_expr(e_expr)? {
                Value::Int(n) => {
                    if !op.count_based && n <= 0 {
                        // For range-based $-[start..end], end must be positive (1-based)
                        return Err(RuntimeError::kinded(
                            "Index",
                            format!("$-[..end] end must be positive (1-based), got {}", n),
                            op.span,
                        ));
                    }
                    if n < 0 {
                        return Err(RuntimeError::kinded(
                            "Index",
                            format!("$-[..] count must be non-negative, got {}", n),
                            op.span,
                        ));
                    }
                    written_end = n;
                    n as usize  // range: 1-based inclusive = 0-based exclusive; count: raw count
                }
                other => return Err(RuntimeError::kinded(
                    "Type",
                    format!("$-[..] end must be an integer, got {}", other.type_label()),
                    op.span,
                )),
            }
        } else { written_end = length as i64; length };

        // count_based: end field holds count → actual_end = start + count
        let end = if op.count_based { start + raw_end } else { raw_end };

        if start > end {
            return Err(RuntimeError::kinded(
                "Index",
                format!("$-[start..end]: start ({}) cannot be greater than end ({})", written_start, written_end),
                op.span,
            ));
        }
        if start > length || end > length {
            // The message is spelled the way the reader spelled it: a count is
            // `$-[2:3]`, a range is `$-[2..3]`, and they are different requests
            // — `[2:3]` asks for three positions from the second, `[2..3]` for
            // two. Printing one as the other told whoever wrote `$-[2:3]` that
            // positions 2 to 3 were out of bounds in a collection that has
            // three. Same rule as GLB-047, on the form it had not reached.
            return Err(RuntimeError::kinded(
                "Index",
                if op.count_based {
                    format!(
                        "$-[{}:{}] out of bounds for collection of length {}",
                        written_start, written_end, length
                    )
                } else {
                    format!(
                        "$-[{}..{}] out of bounds for collection of length {}",
                        written_start, written_end, length
                    )
                },
                op.span,
            ));
        }
        Ok((start, end))
    }

    /// `$-[a..b]` on a collection where it is, with bounds `remove_range_bounds`
    /// has already checked — see `append_in`. An array or a tuple with one
    /// owner closes the gap and copies nothing (BUG-ZYE-014).
    pub(crate) fn remove_range_in(
        collection: &mut Value,
        start: usize,
        end: usize,
        span: zymbol_span::Span,
    ) -> Result<()> {
        // i == j → no-op
        if start == end {
            return Ok(());
        }

        match collection {
            Value::Array(arr) => { zymbol_common::count::make_mut(arr).drain(start..end); Ok(()) }
            Value::Tuple(tup) => { zymbol_common::count::make_mut(tup).drain(start..end); Ok(()) }
            // Removing a RUN of keys by position: same family, same refusal.
            Value::NamedTuple(fields) => Err(RuntimeError::kinded(
                "Type",
                dict_not_positional("d$-[a..b]", fields.first().map(|(k, _)| k.as_str())),
                span,
            )),
            Value::String(s) => {
                s.remove_chars(start, end);
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    /// Evaluate collection find all operator: collection$?? value
    /// Returns an array of indices where value is found
    /// Supports: arrays (element equality), tuples, strings (char/substring search)
    pub(crate) fn eval_collection_find_all(&mut self, op: &CollectionFindAllExpr) -> Result<Value> {
        let collection = self.eval_expr(&op.collection)?;
        let value = self.eval_expr(&op.value)?;

        match collection {
            Value::Array(ref arr) => {
                let indices: Vec<Value> = arr.iter()
                    .enumerate()
                    .filter(|(_, item)| self.values_equal(item, &value))
                    .map(|(i, _)| Value::Int((i + 1) as i64))
                    .collect();
                Ok(Value::array(indices))
            }
            Value::Tuple(ref tup) => {
                let indices: Vec<Value> = tup.iter()
                    .enumerate()
                    .filter(|(_, item)| self.values_equal(item, &value))
                    .map(|(i, _)| Value::Int((i + 1) as i64))
                    .collect();
                Ok(Value::array(indices))
            }
            Value::String(ref s) => {
                let string_chars: Vec<char> = s.chars().collect();
                let positions = match value {
                    Value::String(ref pattern) => {
                        let pattern_chars: Vec<char> = pattern.chars().collect();
                        if pattern_chars.is_empty() {
                            return Err(RuntimeError::kinded(
                                "Index",
                                "$?? pattern must not be empty",
                                op.span,
                            ));
                        }
                        // Every position the pattern starts at, overlapping
                        // (GLB-081, decided 2026-10-03). A pattern longer than the text
                        // is found nowhere — the range below used to slice past
                        // the end and panic (GLB-082).
                        let mut positions = Vec::new();
                        if pattern_chars.len() > string_chars.len() {
                            return Ok(Value::array(positions));
                        }
                        for i in 0..=(string_chars.len() - pattern_chars.len()) {
                            if string_chars[i..i + pattern_chars.len()] == pattern_chars[..] {
                                positions.push(Value::Int((i + 1) as i64));
                            }
                        }
                        positions
                    }
                    Value::Char(ch) => {
                        string_chars.iter()
                            .enumerate()
                            .filter(|(_, c)| **c == ch)
                            .map(|(i, _)| Value::Int((i + 1) as i64))
                            .collect()
                    }
                    _ => {
                        return Err(RuntimeError::kinded(
                            "Type",
                            format!(
                                "$?? on string requires char or string value, got {}",
                                value.type_label()
                            ),
                            op.span,
                        ))
                    }
                };
                Ok(Value::array(positions))
            }
            _ => Err(RuntimeError::kinded(
                "Type",
                format!(
                    "$?? requires an array, tuple, or string, got {}",
                    collection.type_label()
                ),
                op.span,
            )),
        }
    }
}

/// Natural comparison for sort: numbers, texts, characters, booleans.
///
/// Texts and characters go by code point — Rust's `str` order is UTF-8 byte
/// order, which is code point order — in every engine and on every machine
/// (D-05, v0.0.12). The numeric reading of `<` ("10" > "9") is deliberately
/// not used: mixed with texts that are not numbers it is not a total order —
/// "2" < "10", "10" < "1a" and "1a" < "2" — and a sort over it would depend on
/// the order its input came in (D-07). `None` is NaN only: a pair of kinds with
/// no order between them is refused beforehand by [`natural_unordered`].
fn natural_cmp(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Int(x), Value::Int(y))       => Some(x.cmp(y)),
        (Value::Float(x), Value::Float(y))   => x.partial_cmp(y),
        (Value::Int(x), Value::Float(y))     => num::cmp_int_float(*x, *y),
        (Value::Float(x), Value::Int(y))     => num::cmp_int_float(*y, *x).map(std::cmp::Ordering::reverse),
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        (Value::Char(x), Value::Char(y))     => Some(x.cmp(y)),
        (Value::Bool(x), Value::Bool(y))     => Some(x.cmp(y)),
        _ => None,
    }
}

/// The kinds `$^+`/`$^-` order among themselves: numbers (Int and Float
/// together), texts, characters, booleans. Anything else has no natural order.
fn natural_kind(v: &Value) -> Option<u8> {
    match v {
        Value::Int(_) | Value::Float(_) => Some(0),
        Value::String(_) => Some(1),
        Value::Char(_) => Some(2),
        Value::Bool(_) => Some(3),
        _ => None,
    }
}

/// The first pair of elements with no natural order between them, if any: the
/// first element and the first one that does not share its kind, or the first
/// two when that kind has no order at all (arrays, tuples, dictionaries…).
/// `$^+` used to sort such a pair as equal and return the array untouched —
/// reversed, under `$^-` — with no error (D-08, v0.0.12). The pair named is the
/// same in every engine because it does not depend on the sorting algorithm.
fn natural_unordered(items: &[Value]) -> Option<(&Value, &Value)> {
    let first = items.first()?;
    let kind = natural_kind(first);
    for other in &items[1..] {
        if kind.is_none() || natural_kind(other) != kind {
            return Some((first, other));
        }
    }
    None
}

/// The place `path` leads to inside `col`, when nothing but `col` holds any
/// collection on the way: writing there is then seen by nobody else, and copies
/// nothing. `None` otherwise, and for a path that leads nowhere.
pub(crate) fn place_in<'a>(col: &'a mut Value, path: &[Value]) -> Option<&'a mut Value> {
    let Some((step, rest)) = path.split_first() else { return Some(col) };
    let inner = match (col, step) {
        (Value::Array(rc) | Value::Tuple(rc), Value::Int(n)) => {
            let i = position(*n, rc.len())?;
            std::rc::Rc::get_mut(rc)?.get_mut(i)?
        }
        (Value::NamedTuple(rc), Value::String(key)) => std::rc::Rc::get_mut(rc)?.get_mut(key.as_str())?,
        _ => return None,
    };
    place_in(inner, rest)
}

/// Whether `deep_update_in` can write this path where it is: every step before
/// the last lands on an element that is there, through an array, a tuple or a
/// dictionary, and the last one addresses an element of an array or a tuple
/// that is there, or a key of a dictionary — which is added if it is not. Any
/// other shape is `deep_update_value`'s, errors included.
fn deep_path_in_place(col: &Value, inner: &[Value], last: &Value) -> bool {
    let mut at = col;
    for step in inner {
        at = match (at, step) {
            (Value::Array(arr), Value::Int(n)) => match position(*n, arr.len()) {
                Some(i) => &arr[i],
                None => return false,
            },
            (Value::Tuple(tup), Value::Int(n)) => match position(*n, tup.len()) {
                Some(i) => &tup[i],
                None => return false,
            },
            (Value::NamedTuple(fields), Value::String(key)) => match fields.get(key.as_str()) {
                Some(v) => v,
                None => return false,
            },
            _ => return false,
        };
    }
    match (at, last) {
        (Value::Array(arr), Value::Int(n)) => position(*n, arr.len()).is_some(),
        (Value::Tuple(tup), Value::Int(n)) => position(*n, tup.len()).is_some(),
        (Value::NamedTuple(_), Value::String(_)) => true,
        _ => false,
    }
}

/// A 1-based (or negative) position, 0-based, when it is inside `len` — the
/// question `resolve_idx` answers, without the error it builds.
fn position(index: i64, len: usize) -> Option<usize> {
    if index == 0 {
        return None;
    }
    let i = if index < 0 { len as i64 + index } else { index - 1 };
    (i >= 0 && (i as usize) < len).then_some(i as usize)
}

/// Perform a pure functional deep update: set the element at `indices` path to `new_val`.
/// Called by eval_collection_update for `arr[i>j>k]$~ val`.
fn deep_update_value(
    col: Value,
    indices: &[Value],
    new_val: Value,
    span: zymbol_span::Span,
) -> Result<Value> {
    if indices.is_empty() {
        return Ok(new_val);
    }
    let idx = &indices[0];
    // Every step here belongs to an EDIT, so a position into a dictionary is
    // told as one — `d[n>…]$~ value`, as zyjs tells it. Reading the step
    // first gave the read's sentence, `d[n>…]` (step P4-3).
    if let (Value::NamedTuple(fields), Value::Int(_)) = (&col, idx) {
        return Err(RuntimeError::kinded(
            "Type",
            dict_not_positional("d[n>…]$~ value", fields.first().map(|(k, _)| k.as_str())),
            span,
        ));
    }
    // The last step into a dictionary writes its key whether or not it is
    // there, as `d["k"]$~ v` does: reading it first made an absent key fail
    // instead of being added — in the tree-walker only (ZYTW-018).
    if indices.len() == 1 && matches!((&col, idx), (Value::NamedTuple(_), Value::String(_))) {
        return set_at_step(col, idx, new_val, span);
    }
    let sub = get_at_step(&col, idx, span)?;
    let updated_sub = deep_update_value(sub, &indices[1..], new_val, span)?;
    set_at_step(col, idx, updated_sub, span)
}

/// Read the element a navigation step addresses: a key on a dictionary, a
/// 1-based position on anything else.
fn get_at_step(col: &Value, step: &Value, span: zymbol_span::Span) -> Result<Value> {
    if let (Value::NamedTuple(fields), Value::String(key)) = (col, step) {
        return match fields.get(key.as_str()) {
            Some(v) => Ok(v.clone()),
            None => {
                let available: Vec<String> = fields.keys().cloned().collect();
                Err(RuntimeError::kinded(
                    "Key",
                    crate::variables::missing_key_msg(key, &available),
                    span,
                ))
            }
        };
    }
    if let (Value::NamedTuple(fields), Value::Int(_)) = (col, step) {
        return Err(RuntimeError::kinded(
            "Type",
            dict_not_positional("d[n>…]", fields.first().map(|(k, _)| k.as_str())),
            span,
        ));
    }
    match step {
        Value::Int(n) => get_at_idx(col, *n, span),
        other => Err(RuntimeError::Generic {
            message: format!("a navigation step is a position or a key, got {}", other.type_label()),
            span,
        }),
    }
}

/// Replace the element a navigation step addresses. Adds the key when it is not
/// there, exactly as the single-level `d["k"]$~ v` does.
fn set_at_step(col: Value, step: &Value, new_val: Value, span: zymbol_span::Span) -> Result<Value> {
    // By hash, and on `col` itself: it cloned `col` first, so the write had a
    // second owner and copied the whole dictionary every time (GLB-132).
    if let (Value::NamedTuple(_), Value::String(key)) = (&col, step) {
        let Value::NamedTuple(mut fields) = col else { unreachable!() };
        let m = zymbol_common::count::make_mut_dict(&mut fields);
        match m.get_mut(key.as_str()) {
            Some(f) => *f = new_val,
            None => { m.insert(key.to_string(), new_val); }
        }
        return Ok(Value::NamedTuple(fields));
    }
    if let (Value::NamedTuple(fields), Value::Int(_)) = (&col, step) {
        return Err(RuntimeError::kinded(
            "Type",
            dict_not_positional("d[n>…]$~ value", fields.first().map(|(k, _)| k.as_str())),
            span,
        ));
    }
    match step {
        Value::Int(n) => set_at_idx(col, *n, new_val, span),
        other => Err(RuntimeError::Generic {
            message: format!("a navigation step is a position or a key, got {}", other.type_label()),
            span,
        }),
    }
}

/// Read element at 1-based (or negative) integer index from any indexable Value.
fn get_at_idx(col: &Value, index: i64, span: zymbol_span::Span) -> Result<Value> {
    let container = match col {
        Value::Array(_) => "array",
        Value::String(_) => "string",
        Value::NamedTuple(_) => "named tuple",
        _ => "tuple",
    };
    let (len, get_fn): (usize, Box<dyn Fn(usize) -> Value>) = match col {
        Value::Array(arr)  => (arr.len(), Box::new(|i| arr[i].clone())),
        Value::Tuple(tup)  => (tup.len(), Box::new(|i| tup[i].clone())),
        Value::NamedTuple(fields) => (fields.len(), Box::new(|i| fields[i].clone())),
        // A string IS an array of characters and is walked like one
        // (decided 2026-09-22): a step into it yields the character there.
        Value::String(st) => {
            let chars: Vec<char> = st.chars().collect();
            (chars.len(), Box::new(move |i| Value::Char(chars[i])))
        }
        other => return Err(RuntimeError::kinded(
            "Type",
            // Writing through a step that lands on a non-collection fails for
            // the same reason READING through it does, so it says the same
            // thing (GLB-045). Naming the operation told the reader when it
            // happened, never what was wrong.
            format!("cannot index into {} — expected array, tuple, or string", other.type_label()),
            span,
        )),
    };
    let i = resolve_idx(index, len, span, container)?;
    Ok(get_fn(i))
}

/// Return a new Value with the element at 1-based (or negative) integer index replaced.
fn set_at_idx(col: Value, index: i64, new_val: Value, span: zymbol_span::Span) -> Result<Value> {
    match col {
        Value::Array(mut arr) => {
            let len = arr.len();
            let i = resolve_idx(index, len, span, "array")?;
            zymbol_common::count::make_mut(&mut arr)[i] = new_val;
            Ok(Value::Array(arr))
        }
        Value::Tuple(mut tup) => {
            let len = tup.len();
            let i = resolve_idx(index, len, span, "tuple")?;
            zymbol_common::count::make_mut(&mut tup)[i] = new_val;
            Ok(Value::Tuple(tup))
        }
        Value::NamedTuple(mut fields) => {
            let len = fields.len();
            let i = resolve_idx(index, len, span, "named tuple")?;
            zymbol_common::count::make_mut_dict(&mut fields)[i] = new_val;
            Ok(Value::NamedTuple(fields))
        }
        // The write half of the same rule. Only a char or a string goes in,
        // as `$+ on string requires char or string element` already says.
        Value::String(st) => {
            let mut chars: Vec<char> = st.chars().collect();
            let piece = match &new_val {
                Value::Char(c) => c.to_string(),
                Value::String(s2) => s2.to_string(),
                other => return Err(RuntimeError::kinded(
                    "Type",
                    format!("$~ on string requires char or string value, got {}", other.type_label()),
                    span,
                )),
            };
            let i = resolve_idx(index, chars.len(), span, "string")?;
            let mut out = String::new();
            for (n, c) in chars.drain(..).enumerate() {
                if n == i { out.push_str(&piece); } else { out.push(c); }
            }
            Ok(Value::String(out.into()))
        }
        other => Err(RuntimeError::kinded(
            "Type",
            format!("cannot update {} during deep update", other.type_label()),
            span,
        )),
    }
}

/// The navigation path's own index resolution.
///
/// It said `index 0 is invalid — Zymbol uses 1-based indexing` and
/// `index out of bounds: 9 for collection of length 2`, where READING the same
/// position says the sentence the three engines agreed on — with the help, and
/// naming the container. Two sets of words in one engine for one failure, and
/// only one of them aligned; the write half was simply never brought over.
fn resolve_idx(
    index: i64,
    len: usize,
    span: zymbol_span::Span,
    container: &str,
) -> Result<usize> {
    if index == 0 {
        return Err(RuntimeError::kinded(
            "Index",
            "index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)",
            span,
        ));
    }
    let i = if index < 0 { len as i64 + index } else { index - 1 };
    if i < 0 || i as usize >= len {
        // One COMPLETE literal per container, never one template with a hole:
        // the message inventory pairs engines by how a message is built.
        return Err(RuntimeError::kinded(
            "Index",
            match container {
                "array"  => format!("array index out of bounds: index {} for array of length {}", index, len),
                "string" => format!("string index out of bounds: index {} for string of length {}", index, len),
                "named tuple" => format!("named tuple index out of bounds: index {} for tuple of length {}", index, len),
                _ => format!("tuple index out of bounds: index {} for tuple of length {}", index, len),
            },
            span,
        ));
    }
    Ok(i as usize)
}

