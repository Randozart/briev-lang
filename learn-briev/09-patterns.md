# Remember what happened with a latched alarm

A refrigerated cargo sensor sends three readings. At 61 degrees the system is safe. At 82 it crosses a threshold of 75. At 68 it has cooled down again. An operator who checks only the last reading would miss the excursion.

## Store the history that matters

```briev
let alarm: Bool = false;
let samples: List<Int> = [61, 82, 68];
seq foreach sample in samples {
    when sample >= 75 {
        alarm = true;
    };
    println!("{} {}", sample, alarm);
};
```

Each iteration handles one reading. `seq` makes the order explicit. The alarm starts outside the loop, so the third sample inherits the state left by the second.

Here `sample` is an element of `samples`. When the index itself matters,
write `foreach i in 0..n` to visit indices from zero up to, but excluding,
`n`. See [iteration in the SPEC](../spec/SPEC.md#114-iteration).

| Reading | Before | Threshold met | After |
| --- | --- | --- | --- |
| 61 | clear | no | clear |
| 82 | clear | yes | set |
| 68 | set | no | set |

Compare that rule with assigning `alarm = sample >= 75;` on every iteration. At 68 the latter clears the flag. The assignment answers whether it is hot **now**. The first program remembers whether it has been hot **since the last reset**.

## Decide who may clear it

The [thermal monitor](../examples/readme/thermal-monitor.rbv) gives the operator a separate acknowledgment action. Its guard is `alarm && reading < limit`. The left side requires a latched alarm. The right side prevents clearing it while the sensor still reads hot.

Build the monitor with `./target/release/brievc build examples/readme/thermal-monitor.rbv --out target/learn/web`. Open the resulting HTML and advance two samples. Try acknowledging at each step.

## Exercise

What happens at exactly 75? The sample sets the flag because equality satisfies `>=`. Acknowledgment needs a strictly lower reading. Add 75 after 68 and predict when the operator can clear the alarm. This boundary is worth testing even if none of your recorded samples happened to equal the threshold.
