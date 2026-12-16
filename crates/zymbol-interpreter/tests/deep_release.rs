//! GLB-154: releasing a value nested millions of levels deep never recurses.
//! The value is built and released on a thread with a 256 KiB stack, which a
//! recursive release of this depth overflows many times over.

use zymbol_interpreter::Value;

fn on_small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(256 * 1024).spawn(f).unwrap().join().unwrap();
}

#[test]
fn every_collection_kind_releases_a_million_levels_without_recursion() {
    on_small_stack(|| {
        let mut v = Value::Int(1);
        for i in 0..1_000_000u32 {
            v = match i % 3 {
                0 => Value::array(vec![v, Value::Int(2)]),
                1 => Value::tuple(vec![Value::Unit, v]),
                _ => Value::named_tuple([("k".to_string(), v)]),
            };
        }
        drop(v);
    });
}

#[test]
fn a_shared_level_is_left_to_its_other_owner() {
    let inner = Value::array(vec![Value::Int(7)]);
    let outer = Value::array(vec![inner.clone(), inner.clone()]);
    drop(outer);
    assert_eq!(inner, Value::array(vec![Value::Int(7)]));
}
