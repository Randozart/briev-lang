# Functions with results

A dispatcher needs to know how many trips a shipment will take. Each trip can carry four crates. A single leftover crate still needs a trip.

```briev
defn trips(crates: Int) -> Int {
    when crates <= 0 {
        term 0;
    };
    term 1 + (crates - 1) / 4;
};

println!(trips(0));
println!(trips(4));
println!(trips(5));
```

This prints 0, 1 and 2. Trace the last call. Set one crate aside to reserve a trip. Four crates remain, which require one more trip. For four crates, only three remain after setting one aside, so integer division contributes zero extra trips.

## The caller and the result

The argument is the expression supplied by the caller. The parameter `crates` is the name used inside the function. The arrow in `trips` declares its result type. Each path returns an integer, so you can pass the result straight to another call.

## Infer the result from the body

```briev
defn double(x: Int) {
    x * 2
}

defn double_with_term(x: Int) {
    term x * 2;
}

println!(double(21));
println!(double_with_term(21));
```

Both calls print `42`. Briev infers `Int` from the returned value. In
`double`, the last expression has no semicolon, so it is the function's
tail and supplies its result. `term x * 2;` returns the same value
explicitly. A `defn` can omit its contract as these examples do. Add a
[contract](02-contracts.md) when you need to state what callers must
provide or what the result guarantees.

## Complete without returning a value

```briev
defn complete(ready: Bool) {
    when ready {
        term;
    }
}
```

`complete` has no value return, so its result type is `Void`. With
`true`, bare `term;` exits early. With `false`, the function reaches
the closing brace and completes without a value. Spell `-> Void` if you
want that requirement in the signature. A value tail in a `-> Void`
function is a compile-time error.

[Function semantics](../spec/SPEC.md#91-functions)

## Recursion

```briev
defn factorial(n: Int) -> Int {
    when n <= 1 {
        term 1;
    };
    term n * factorial(n - 1);
};

println!(factorial(4));
```

For small nonnegative inputs, each recursive call reduces the argument. Four waits for three, three waits for two, and two waits for one. The base case returns one. The pending multiplications then produce 2, 6 and 24. Without a base case, calls would keep accumulating.

## Exercise

Generalize `trips` to accept a second parameter `capacity: Int`. For a positive capacity, replace the divisor with that parameter. Check `trips(9, 3)` and `trips(10, 3)`. The answers are three and four. Decide how callers must handle an invalid capacity before division.

The [function companion](examples/ch04_functions.bv) shows explicit contracts and a bounded factorial input. Run `./target/release/brievc test learn-briev/examples/ch04_functions.bv` to compare its output with the [golden file](examples/ch04_functions.golden).
