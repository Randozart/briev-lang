# From a script to a reactor

Imagine a dock with three empty loading bays. Each arrival fills one bay. Print the occupied count after every arrival and announce when the dock is full.

## Start with a fixed sequence

```briev
println!("Occupied 1");
println!("Occupied 2");
println!("Occupied 3");
println!("Full");
```

This works because you know every line in advance. If the dock grows to fifty bays, the interesting part is the rule that repeats. Keep a count and make that rule explicit.

## Give the program state

```briev
let occupied: Int = 0;
let capacity: Int = 3;

sync<dock> node arrive [occupied < capacity][occupied == capacity] {
    occupied += 1;
    println!("Occupied {}", occupied);
    term;
};

sync<dock> node close [occupied == capacity][true] {
    println!("Full");
    endprogram 0;
};
```

Save this as `dock.bv`. From the compiler checkout run `./target/release/brievc build dock.bv --out target/learn` followed by `./target/learn/dock`. Compare the output with the script. Both produce the same four lines.

## Read the two pairs of brackets
The first pair is a **guard**. It answers whether a node is eligible to fire now. The second is a **goal**. It describes the state the work aims to reach. For `arrive`, the first firing leaves the dock at one occupied bay. The guard still holds, so another arrival is possible.

| Before | Eligible node | What changes | Output |
| --- | --- | --- | --- |
| 0 | arrive | 0 becomes 1 | Occupied 1 |
| 1 | arrive | 1 becomes 2 | Occupied 2 |
| 2 | arrive | 2 becomes 3 | Occupied 3 |
| 3 | close | Process exits | Full |

Watch the last two rows. At two occupied bays, only `arrive` can fire. When the reactor checks again at three, only `close` can fire. A count cannot be both below capacity and equal to it at the same check.

**Why is `sync<dock>` in the listing?** The compiler currently asks for a concurrency classification even though these guards exclude each other ([issue #291](https://github.com/Randozart/briev-lang/issues/291)). Keep the annotation to run the example. The guards determine the order. A group barrier waits for members that fired together, and here there is never a second member to wait for.

Inside `arrive`, `occupied += 1;` means `occupied = occupied + 1;`. It reads the current count, adds one and stores the result. The matching subtraction is `occupied -= 1;`. `term;` ends one firing. The reactor can then evaluate which work is eligible. `endprogram 0;` ends the whole process with a successful exit status.

## Change the starting state

Set `occupied` to 2. Which lines disappear? Try 3 next. The first run prints `Occupied 3` and `Full`. The second prints only `Full` because the close guard already holds.

Try a capacity of zero with an empty dock. The same close rule handles that case. Now reason about an invalid initial count of four with capacity three. Neither guard holds. The program needs an explicit policy for that starting state. We will add one in the reactor lesson.

[Core model](../spec/SPEC.md#2-core-model)
