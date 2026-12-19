// Rust host for the Briev GLUE library — plain C ABI calls, no marshalling.
mod briev_bindings;

use briev_bindings::*;

fn main() {
    unsafe {
        let h = feature_hash(1000, 42);
        let a = add(3, 4);
        println!("feature_hash(1000, 42) = {h}");
        println!("add(3, 4) = {a}");
    }
}
