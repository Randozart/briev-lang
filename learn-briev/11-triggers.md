# Count transitions from a sensor

A door sensor sends 0 when closed and 1 when open. You receive six readings. How many times did the door open?

```text
0  1  1  0  1  0
```

There are three high readings. The door opened twice. The second consecutive 1 reports a door that stayed open. To distinguish these cases the program needs one bit of history.

## Replay the input on your desktop

```briev
let previous: Int = 0;
let openings: Int = 0;
let samples: List<Int> = [0, 1, 1, 0, 1, 0];
seq foreach sample in samples {
    when previous == 0 && sample == 1 {
        openings = openings + 1;
    };
    previous = sample;
    println!("{} {}", sample, openings);
};
```

Read the columns as the current sample and the running count. The counts should be 0, 1, 1, 1, 2, 2. At the end of each iteration `previous` holds the value we will need on the next pass. Move that assignment above the comparison and trace the first two samples. You would be asking whether the same number is both zero and one.

## Where a real sample comes from

On a target with a documented memory map, an addressed trigger can supply a value. This is a declaration to read, with an illustrative address.

```text
trg sensor @ 0x1000;
```

The device supplies the value of `sensor`. You can read it into a local sample and use that one observation throughout the comparison. Two separate hardware reads might see different values. Keep `previous` in ordinary writable state. An addressed trigger is read-only. For hardware with separate control and status registers, a `device` describes which registers allow reads or writes.

Never run a made-up address on your computer. Consult the target's register map for address, width and access permissions. [Triggers and external events](../spec/SPEC.md#13-triggers-and-external-events) describes the declarations.

## What can this counter miss?

Start the sequence with 1. Initializing `previous` to zero assumes the door was closed before recording began. If you have no such information, initialize from the first reading and start comparing at the second. Now imagine an entire open and close between two samples. Both observations are zero. No choice of initial value recovers that opening. The device would need to retain the event or notify the program when it happens.
