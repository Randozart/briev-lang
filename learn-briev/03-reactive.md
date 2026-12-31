# Follow the reactor

Combine the delivery rule with the function from the previous lesson. The dock must also handle an invalid starting count. Decide what to do when the dock is already over capacity before scheduling any deliveries.

```briev
let loaded: Int = 0;
let capacity: Int = 10;
let batch: Int = 4;

defn fit(amount: Int, room: Int) -> Int {
    when amount > room {
        term room;
    };
    term amount;
};

node deliver [loaded < capacity][loaded == capacity] {
    let space: Int = capacity - loaded;
    loaded += fit(batch, space);
    println!("Loaded {}", loaded);
    term;
};

node finish [loaded == capacity][true] {
    println!("Full");
    endprogram 0;
};

node overflow [loaded > capacity][true] {
    println!("Over capacity");
    endprogram 1;
};
```

Save the file as `cargo.bv` and build it with `./target/release/brievc build cargo.bv --out target/learn`. Run `./target/learn/cargo`. You should see loads of 4, 8 and 10 followed by `Full`.

## Read the handoff

| Loaded | Remaining | Amount accepted | Next state |
| --- | --- | --- | --- |
| 0 | 10 | 4 | 4 |
| 4 | 6 | 4 | 8 |
| 8 | 2 | 2 | 10 |
| 10 | 0 | Finish fires | Exit 0 |

At ten, the delivery guard becomes false and the finish guard becomes true. These three guards partition the possible values of `loaded` relative to `capacity`. Exactly one holds at a time. Their order in the file plays no part in this argument.


## Join work before publishing it

Now imagine two inspectors checking the same delivery. One weighs it and the other counts the crates. Both can start together. The dock needs both results before it can publish a receipt.

A `sync<group>` join waits for the group's members that fired. In a
two-worker stage, each worker can produce its part of the output and set
its own completion flag. The publication node's guard
`[leftDone && rightDone]` says which results it needs. It can become
eligible when the scheduler next samples the guard after the join.
If only one worker fired and reported completion, the guard stays false
until the other result is ready. Support for this join on pinned native
workers is tracked in [issue #273](https://github.com/Randozart/briev-lang/issues/273).

## Inspect the graph

Run `./target/release/brievc mermaid cargo.bv`. Find the state written by `deliver` and read by `finish`. Then run `./target/release/brievc reactor-proof cargo.bv` and compare the reported evidence with the table. For this explicitly scheduled example the proof tool reports `unknown`. It needs a wider model. The trace checks one run with a batch of four and gives no guarantee for arbitrary batches.

## Exercise

Set the initial count to 11. The error branch prints `Over capacity` and exits with status 1. In a shell, run `echo $?` immediately afterwards to see it.

What if the batch could be zero? Before running such a version, add a guard requiring a positive batch for delivery and a separate error case for a nonpositive batch while space remains. Otherwise the same state could repeat forever.

[Reactive recipes](../docs/guides/reactive-recipes.md) · [Node semantics](../spec/SPEC.md#94-nodes)

## Show a control when either condition holds

In a rendered Briev view, a dock can show a warning while a load is too large or the gate is closed. With Boolean fields `ready` and `closed` and an integer `loaded`, try this inside `<view>`.

```html
<p b-show="ready && (loaded > 10 || closed)">Check the dock.</p>
```

Change only `closed` and the warning updates. Without parentheses, `&&` binds first, so a closed gate would show the warning even before the dock was ready. Use `b-hide` to invert the whole condition.
