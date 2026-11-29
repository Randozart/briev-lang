# Welcome to Briev! 🎉

A good place to start is with one piece of state and one question: what change would make this program do something? Randy got the idea for describing a world with predicates from *Dialog*, and the idea for reacting to changes from React. The [origin story](../docs/philosophy.md) explains where Rust and the compiler fit into that picture.

## A first program

Here is the [native hello example](../examples/hello.bv).

```briev
let tick: Int = 0;

node main [tick == 0][tick == 1] {
    println!("hello from briev");
    tick = 1;
    term;
};
```

At startup, `tick` is zero, so the node can fire. It prints a greeting and sets `tick` to one. Now its goal holds and its guard is false. For a node that takes several firings to reach its goal, try the [counter in the README](../README.md#what-does-that-look-like).

The extension matters. This example is a `.bv` program that you can compile to a native executable. In the browser counter, a button calls a `txn` and a view displays the resulting state. Compare the [browser source](../examples/counter.rbv) or see the [file-icon guide](../README.md#language-variants) for the other variants.

## Where to go next

- [Reading the symbols](00a-base-design.md) explains how to read a Briev expression.
- [Basics](01-basics.md), [contracts](02-contracts.md) and [reactive nodes](03-reactive.md) develop the state model.
- The [tutorial index](README.md) covers functions, types, FFI and the later lessons. The [language specification](../spec/SPEC.md) defines the current syntax and proof boundaries.
