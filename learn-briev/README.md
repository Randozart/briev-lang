# Learn Briev

Start with a tiny program and trace one transition at a time. Each chapter points to a runnable example or to the reference for target-specific material.

Build the compiler using the [repository instructions](../README.md#try-it). Commands in this tutorial assume you are in the compiler checkout with `target/release/brievc` available.

Save each native program in a separate file. Predict its output before compiling, then change one boundary value and explain the difference. File-scope print macros require an updated compiler. The first lesson includes an explicit entry for older builds.

## Build a loading dock

- [Your first Briev script](00-welcome.md)
- [From a script to a reactor](00a-base-design.md)
- [State, arithmetic, and branches](01-basics.md)
- [Guards, preconditions, and goals](02-contracts.md)
- [Follow the reactor](03-reactive.md)

## Model cargo, connect a view and test it

- [Functions with results](04-functions.md)
- [Records, alternatives, and lists](05-data-types.md)
- [Strings, slices, and a tiny command parser](06-string.md)
- [Follow a value across a C boundary](07-ffi.md)
- [Put a counter in the browser](08-examples.md)
- [Remember what happened with a latched alarm](09-patterns.md)
- [Turn an example into a regression test](10-best-practices.md)

## Handle external data and choose a target

- [Count transitions from a sensor](11-triggers.md)
- [Run the same rule with two source profiles](12-pragmas.md)
- [Measure a label in bytes, characters and entries](13-projections.md)
- [Who runs the next step?](14-accel.md)
- [Make a unit part of the type](15-custom-types.md)
- [Trace a macro from source to output](16-plugins.md)
- [Parse a manifest without losing errors](17-extensible-lexer.md)
- [Unpack a signed sample in portable assembly](18-packed-samples.md)

## Reference

- [Language specification](../spec/SPEC.md)
- [Quick reference](../spec/QUICK-REFERENCE.md)
