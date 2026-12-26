# Guards, preconditions, and goals

Suppose a dock can take ten crates. A hauler delivers four at a time. What happens when there are only two spaces left?

## Trace an overshoot

Starting at zero, repeated additions of four produce 4, 8, 12. A guard of `loaded < 10` admits the third load. A goal of `loaded == 10` describes your intention, yet the assignment still adds four.

To make the last delivery fit, calculate the remaining space and use the smaller of the two quantities.

```briev
defn fit(batch: Int, room: Int) -> Int {
    when batch > room {
        term room;
    };
    term batch;
};

println!(fit(4, 10));
println!(fit(4, 6));
println!(fit(4, 2));
```

The results are 4, 4 and 2. Here `term room;` returns immediately. The final statement runs only when the early return was skipped.

## Put a contract on a function

```briev
defn double(x: Int) [x >= 0][term == 2 * x] -> Int {
    term x + x;
};

println!(double(21));
```

The first bracket states the caller's obligation. The second states the promised result for a successful call. Within the postcondition, `term` names the returned value. Inside the body, `term x + x;` produces that value. Substituting 21 for `x` lets you check both sides of the equality by hand.

## When you need only one side

A `defn` can omit both clauses. A single `[room > 0]` on `fit` would require positive room. The target grammar also allows `[room > 0]]` for that requirement and `[[term <= room]` for just the result bound. Ordinary functions in the December 26 baseline reject the asymmetric spellings. Use `[true][term <= room]` for that result bound with this compiler.

The [staged reflection design](../docs/architecture/semantic-transparency.md) also lets a library promise `[[!::Allocates]` or a caller require `check !fit::Allocates;`. These ask about the selected implementation. The logical allocation effect is a separate question.

## What if a test supplies a different clock?

In the [staged environment design](../docs/architecture/semantic-transparency.md#9-environmental-dependencies), `env clock: Clock;` asks for a registered provider. A test can supply a simulated clock at import. If the caller requires `check !clock.now::Blocks;`, the substitute must meet that requirement too. A matching result type alone cannot establish it. Direct intrinsic calls such as `ClockMonotonicNs#()` need no declaration.

## What changes for a node?

A caller chooses the arguments to a function. The reactor evaluates node guards against the current state. The dock's first arrival can finish at four while the overall goal remains ten. To reason about progress, track the distance `capacity - loaded`. Every positive delivery that fits reduces that distance without passing zero.

## Exercise

Which conditions does `fit` need for that progress argument? Try `fit(0, 6)`. Zero fits, yet another identical delivery leaves the dock unchanged. Require a positive batch and positive remaining space whenever a delivery fires. The result should be positive and at most the available space.

Use `--verify-bodies` with a build to request body verification. Read the resulting report for which obligations the compiler could establish. [Contract rules](../spec/SPEC.md#101-contracts)
