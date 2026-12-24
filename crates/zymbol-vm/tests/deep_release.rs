//! GLB-154: releasing a value nested millions of levels deep never recurses.
//! The value is built and released on a thread with a 256 KiB stack, which a
//! recursive release of this depth overflows many times over.

use std::rc::Rc;

use zymbol_common::{Dict, Items};
use zymbol_vm::Value;

fn on_small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(256 * 1024).spawn(f).unwrap().join().unwrap();
}

#[test]
fn every_collection_kind_releases_a_million_levels_without_recursion() {
    on_small_stack(|| {
        let mut v = Value::Int(1);
        for i in 0..1_000_000u32 {
            v = match i % 4 {
                0 => Value::Array(Rc::new(Items::from(vec![v, Value::Int(2)]))),
                1 => Value::Tuple(Rc::new(Items::from(vec![Value::Unit, v]))),
                2 => Value::NamedTuple(Rc::new([("k".to_string(), v)].into_iter().collect::<Dict<Value>>())),
                _ => Value::Closure(0, 0, Rc::new(Items::from(vec![v]))),
            };
        }
        drop(v);
    });
}

#[test]
fn a_shared_level_is_left_to_its_other_owner() {
    let inner = Value::Array(Rc::new(Items::from(vec![Value::Int(7)])));
    let outer = Value::Array(Rc::new(Items::from(vec![inner.clone(), inner.clone()])));
    drop(outer);
    match inner {
        Value::Array(rc) => assert_eq!(rc.len(), 1),
        _ => unreachable!(),
    }
}
