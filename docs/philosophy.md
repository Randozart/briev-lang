# Briev: Design Philosophy

## Progressive disclosure of complexity

**A programmer should be able to start with the problem at hand and see how Briev solves it. Ask for an explicit decision when the choice affects correctness or the programmer’s intent.**

Suppose a dock has three loading bays. To print a sign, the entire contents of `sign.f.bv` can be one line.

```text
println!("Three bays available")
```

The sign needs no knowledge of scheduling. Briev supplies an entry point and standard imports. If you wonder where they came from, the [first lesson](../learn-briev/00-welcome.md) shows how to inspect the compiler’s work. You can learn what the compiler did without rewriting the program.

Now give the dock operator an Arrive button. What should a fourth click do? The compiler cannot infer the dock’s capacity policy. In the [browser version](../learn-briev/08-examples.md), the guard `count < 3` makes the decision visible beside the operation it controls. In a [native reactor](../learn-briev/00a-base-design.md), a guard can govern arrivals without a button.

That distinction matters across Briev’s dialects. A browser supplies clicks. A circuit designer may need to specify a clock. A systems programmer may need to describe a foreign calling convention. The common questions are what can change, under which conditions, and what must hold afterwards. Each domain supplies its own constraints.

### Questions for a new language feature

- **What can a beginner safely omit?** Give a common case a predictable default. A one-shot script can get a generated entry point.
- **How can the programmer inspect that default?** Show the generated work and explain where it came from. A diagnostic should point back to the source the programmer wrote.
- **When does the programmer need to choose?** If two plausible choices change observable behavior, make the decision explicit. For example, two eligible operations that share state may need an ordering policy.
- **What survives the next step?** A change in notation should preserve meaning. Moving from `.bv` to `.f.bv` changes the punctuation and layout rules while leaving the script’s behavior intact.

## Native performance

Briev’s semantic model lets a programmer describe when work may happen while leaving the compiler room to choose how to execute it. That freedom helps a general-purpose language deliver native code that can match or beat equivalent C programs on some workloads.

Consider the dock again. If each arrival adds one to the count until the dock fills, the guard depends on a value the program itself controls. The count can change at runtime even when the compiler knows exactly where to check it. For eligible sequential programs, the native backend can put the guard and update directly in a loop in `main`. LLVM can then keep the count in a register across iterations, avoiding repeated loads and stores.

That [direct loop optimization](architecture/a006-dispatch.md) has limits. For example, a device can change a memory-mapped register independently of the program. The compiler must respect those observations. Briev uses a different execution path for programs with memory-mapped I/O or asynchronous transactions.

### What the measurements show

The [13 December 2026 runtime suite](../benchmarks/results/2026-12-13b-runtime-suite.md) compared Briev and C on the same Intel Xeon E5-1620 v4. These three programs produced matching outputs. Lower times are faster.

| Workload | Briev | C |
| --- | --- | --- |
| Floating-point arithmetic (`float_math_nonzero`) | 0.1464 s | 0.1471 s |
| N-body simulation (`nbody_newton`) | 3.5717 s | 5.5519 s |
| Ring buffer (`ring_buffer`) | 0.0648 s | 0.0469 s |

The arithmetic times were within 1% of each other. Briev took about 36% less time for the simulation, and C was faster on the ring buffer. The suite recorded one timing per program at commit `b901da4e8`. It shows what those builds achieved on that machine. It cannot tell us how much any one optimization contributed.

## How Briev came about

The section “How Briev came about” comes from Randy’s original introduction to Briev. For a first program and the current file icons, see the [README](../README.md#language-variants).

The main sources of inspiration are Rust (by Graydon Hoare and the Rust community) and Dialog (by Linus Åkesson). Specifically the fact that both have a very strict compiler, that catches bad code before it ever compiles, simply through smart conventions. Especially the declarative nature is inspired by Dialog, as a direct successor of Prolog, since Dialog showed that setting up a series of predicates could be sufficient to have a compiler figure out a complex runtime capable of simulating a world. And the reactor loop? That was inspired by, well... React. As such, everything in Briev is designed to, in some way, aid in predictable runtime cascades. You set up the first billiard ball, and based on the variables present describing the overall "state", the rest of the balls predictably scatter.

Note that much of this language design was inspired by designing a language that would be impossible for an LLM to get wrong. Therefore it feels important to me to disclaim a lot of AI has been used in building this compiler. The design is fully my own (Randy Smits-Schreuder Goedheijt), but much of the programming was handled by LLMs, and the verification by hand and a series of unit tests (which LLMs somehow manage to cut the corners of). As such, you will find comments, markdown files and many more typical signs of LLM usage in this repository. These all exist to help steer the LLM into *correctly* modifying and applying the design decisions I have made, as it would otherwise be prone to hallucinate a novel language like this. Ergo, you will find a veritable library of markdown files written by AI, just to make sure everything got documented as I went.

If you've gotten this far, I thank you for reading, and I hope you will have enjoyed your *Briev* time here so far.

Regards,

**Randy**

## Topology over timing

When we sit down to write software, write specifications and build systems, the first thing we do is not make a list of commands. We write a flowchart.

Take a counter and two buttons. The counter owns a number. Clicking one button can change it; the view depends on it. You can draw those relationships before deciding whether a browser event wakes the program or a native reactor runs it. That drawing is what I mean by topology. The example in [Rendered Briev](../examples/counter.rbv) makes the connections visible: the button names a transaction and the text names the state it displays.

Where does this thesis end? Honestly: we do not know yet. A square is a square whether it’s drawn in the sand or forged in steel. How much of a program can you carry from software into actual hardware before you need to say something new about its material?

## Contracts and the compiler

A guard records something the author knows. If the compiler can prove the guard always holds at a particular use, it can omit the branch and leave the reason in the source. This is why contracts matter to optimization. The [proof-consumption work](plans/2026-10-26-proof-consumption-ledger.md) records a concrete example. The [specification](../spec/SPEC.md) describes the obligations the compiler checks.

### No magic, but I had to compromise somewhere.

I also want to be able to see when I am asking the compiler for special treatment. Look at `Print#`, an intrinsic, and `println!`, a compile-time expansion. The marks tell the reader something about how those names work before they have to look up either one. The [design tutorial](../learn-briev/00a-base-design.md) takes that idea down to the individual symbols.

### Friction is a signal...

A guard asks “what must be true for this to execute?” In the counter, `when count >= limit` would put the condition beside the work it controls. For a choice among values, an exhaustive `match` lets the compiler point to a case you missed.

### ...but the compiler must help you through it.

Friction without explanation is frustration. If the compiler says “no,” it should say “here is the path I can accept.” When a proof fails I want to see the obligation. When two imports disagree I want the two names and where they came from. The friction exists to make you think, not to waste your time.
