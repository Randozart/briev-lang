# Briev

Briev is a systems language for writing programs as state transitions. When I draw a flowchart, I usually know what has to be true to get from one box to the next. I wanted a way to put that knowledge in the program.

It’s pronounced *Brief*. That was the original name, but it turns out quite a few people had already had that idea.

## How Briev came about

The main sources of inspiration were Rust, by Graydon Hoare and the Rust community, and *Dialog*, by Linus Åkesson. I liked how much a strict compiler could catch just through good conventions. Dialog, in the tradition of Prolog, showed me something else: you could describe a world with predicates and give a player room to act in it. I wanted to see how far that idea would go in a systems language.

And the reactor loop? That was inspired by, well... React. You set up the first billiard ball, and based on the variables present describing the overall state, the rest of the balls predictably scatter. In Briev, one node can change the state that makes the next node eligible to fire.

There was another design question from the beginning: could I make a language so explicit that it would be impossible for an LLM to get it wrong? That was the ambition. The [design philosophy](docs/philosophy.md) gives the longer account, including how LLMs were actually used to build the compiler.

<table>
<tr>
<td rowspan="2" align="center"><img src="assets/syn_present.png" width="200" alt="Syn presenting the Briev family"><br><strong>Syn, the Cybersphinx</strong><br><sub>For those people who like a mascot to come with their language.</sub></td>
<td align="center"><img src="assets/briev-logo.svg" width="135" alt="Briev"><br>Native · <code>.bv</code></td>
<td align="center"><img src="assets/r-briev-logo.svg" width="135" alt="Rendered Briev"><br>Web · <code>.rbv</code></td>
<td align="center"><img src="assets/a-briev-logo.svg" width="135" alt="Accelerated Briev"><br>GPU · <code>.abv</code></td>
</tr>
<tr>
<td align="center"><img src="assets/e-briev-logo.svg" width="135" alt="Electronics Briev"><br>Electronics · <code>.ebv</code></td>
<td align="center"><img src="assets/s-briev-logo.svg" width="135" alt="Silicon Briev"><br>Silicon · <code>.sbv</code></td>
<td align="center"><img src="assets/d-briev-logo.svg" width="135" alt="Data Briev"><br>Data · <code>.dbv</code></td>
</tr>
</table>

## What does that look like?

Suppose I want a counter to print the numbers one through three and report when it’s done. I know where it starts, when another increment makes sense, and where it should stop. In Briev I can write those things down directly. [Full source](examples/readme/counter.bv)

![Briev counter with a configurable limit, a guarded increment node, and a finish node that prints the final count and exits](assets/screenshots/readme-counter.png)

The first pair of brackets on `increment` gives its guard. The second gives its goal. After the first firing, `count` is one. That is a perfectly good intermediate state. `term;` ends the firing, and the guard lets the node fire again. When the count reaches the limit, `finish` prints the total and exits.

That distinction matters to me. The goal tells you where the work is going, even when getting there takes several firings. [Language specification](spec/SPEC.md) · [Topology over Timing](PRAXIS.md)

## Try it

The commands below were tested on Linux. For a fresh checkout, the [CI setup](.github/actions/compiler-tools/action.yml) lists the Rust, LLVM and solver tools used to build and test the compiler.

Build and run the native counter from the repository root. It counts to three by default. Set `BRIEV_COUNT` to choose a different limit at runtime.

```sh
cargo build --release --bin brievc
./target/release/brievc build examples/readme/counter.bv --out target/demo/native
./target/demo/native/counter
BRIEV_COUNT=5 ./target/demo/native/counter
```

For the web version, try the counter already in the repository. Its state starts at five, and the buttons call transactions on the counter object. The markup and the transactions live in the [same source file](examples/counter.rbv).

```sh
./target/release/brievc build examples/counter.rbv --out target/demo/web
```

Open `target/demo/web/counter.html` in a browser. The first **+** should take the seeded counter from five to six. There’s a second counter on the page so you can see what happens to the other instance when you click.

For a GPU example, try two nodes with opposing guards. One fills its array while the other stays quiet.

```sh
./target/release/brievc run tests/fixtures/abv_guarded_dispatch.abv --out target/demo/gpu
```

The [Accelerated Briev guide](docs/guides/running-abv.md) shows how to reuse the executable or call the GPU runtime from a host.

### Draw the reactor

Use the native counter to generate a Mermaid diagram.

```sh
./target/release/brievc mermaid examples/readme/counter.bv > counter.mmd
```

The diagram shows top-level reactive nodes, their guards and goals, triggers, and
the state names their guards and bodies reference or assign. These are static
relationships. They describe where to look in the source. The diagram currently
covers direct references by name, so a local binding that shadows a state name
may appear as a reference to that state. Execution order, object members and
effects reached through calls are outside this view.

Run `brievc reactor-proof program.bv` to inspect a closed native reactor with
scalar state. The report can show quiescent exit, an unreachable node, a
repeatable cycle, or a concrete state where multiple guards are true and
their nodes touch the same state. Inconclusive cases print `unknown`.
See the [reactor proof model](docs/architecture/reactor-flow-proofs.md) for the scope.

## Writing Briev

### Braces or indentation

This command parser uses a slice to read the one-byte command prefix and `match` to interpret it. The `test` block checks valid and invalid commands. In `.f.bv`, indentation marks the blocks and statement semicolons disappear. Both files run the same program and check the same cases. [Brace source](examples/readme/command.bv) · [Indented source](examples/readme/command.f.bv)

![Command parser and test block in brace-delimited Briev](assets/screenshots/command-braces.png)

![The same command parser and test block in indented Briev](assets/screenshots/command-indented.png)

In brace-delimited Briev, the semicolon after a function’s closing brace is optional. Both spellings mean the same thing. Use whichever feels natural or matches your muscle memory.

```briev
defn twice(n: Int) -> Int {
    term n + n;
};
```

```briev
defn twice(n: Int) -> Int {
    term n + n;
}
```

### A value outlives a call

`record` creates a sensor reading and appends it with `<-`. The caller reads the entry from the returned list after `record` has finished and prints `Sensor 7: 23 C`. The reading’s lifetime follows the list that carries it. [Runnable source](examples/readme/readings.bv)

![The record function appending a local reading to a list, and its caller reading that entry after record returns](assets/screenshots/reading-lifetime.png)

The compiler rejects an explicit free of an allocation it can prove is being returned to the caller. The regression test checks that the diagnostic names the allocation, explains where it goes, and tells the reader to remove the free. [Compiler diagnostic test](tests/escape_free_ownership.rs#L51) · [Memory rules](spec/SPEC.md#143-free-and-keep)

## Ecosystem

### Language variants

The family portraits above are the logos. These are the little symbols you’ll see on the files.

| File icon | Extension | What you write and what it becomes |
|---|---|---|
| <img src="assets/briev-icon.svg" width="25" alt=""> **Briev** | `.bv` | General systems programs. LLVM produces native code; the target triple selects hosted Linux or a freestanding target. |
| <img src="assets/r-briev-icon.svg" width="25" alt=""> **Rendered Briev** | `.rbv` | A view and the state behind it. The browser runs WebAssembly, and JavaScript connects the program to the page. |
| <img src="assets/a-briev-icon.svg" width="25" alt=""> **Accelerated Briev** | `.abv` | A reactor whose nodes can run as GPU kernels. The build emits a host runner and device images for Vulkan or CUDA. |
| <img src="assets/e-briev-icon.svg" width="25" alt=""> **Electronics Briev** | `.ebv` | Components, pins and connections on a board. The electronics backend checks circuit rules and produces netlists. |
| <img src="assets/s-briev-icon.svg" width="25" alt=""> **Silicon Briev** | `.sbv` | Logic intended to become hardware. The silicon backend lowers the design through CIRCT. |
| <img src="assets/d-briev-icon.svg" width="25" alt=""> **Data Briev** | `.dbv`, `.dbvl` | Structured or line-oriented data. Briev itself uses these formats for configuration. |
| <img src="assets/bad-icon.svg" width="25" alt=""> **Briev Assembly Dialect** | `.bad` | Portable assembly with target-specific instruction paths when you need to work close to the machine. |
| <img src="assets/beast-icon.svg" width="25" alt=""> **Beast** | `.beast`, `.beastpack` | The syntax tree in serialized form, for inspection and metaprogramming. |

### What the files look like

`$defn` defines a compile-time composite. Here, `aligned_size!(4)` expands where it’s called and gives the node a value. [`.bv` source](examples/syntax/meta/val-composite.bv#L8-L18)

![Native Briev with a highlighted compile-time composite declaration and expansion](assets/screenshots/native-composite.png)

The counter’s markup binds its text to `count` and its buttons to transactions on the same object. [`.rbv` source](examples/counter.rbv#L24-L31)

![Rendered Briev counter with highlighted HTML tags, text binding and click handlers](assets/screenshots/rendered-counter.png)

Two GPU nodes write to different arrays. The guards select which one gets to run. [`.abv` source](tests/fixtures/abv_guarded_dispatch.abv#L10-L20)

![Accelerated Briev reactor with two guarded nodes writing to arrays](assets/screenshots/accelerated-reactor.png)

A connector, resistor and LED carry electrical values and part information. The rest of the file gives the circuit’s pin and current constraints. [`.ebv` source](examples/electronics/led_blinker.ebv#L21-L44)

![Electronics Briev declarations for a connector, resistor and LED with units](assets/screenshots/electronics-led.png)

The declarations here are the pins on a die. The pin classes describe how each one can be used. [`.sbv` source](examples/silicon/sensor_die.sbv#L15-L19)

![Silicon Briev die boundary with I/O, power and ground pins](assets/screenshots/silicon-pins.png)

The structured form gives a registry entry a schema. [`.dbv` source](examples/data-briev/registry.dbv)

![Data Briev schema with a key and four typed fields](assets/screenshots/data-schema.png)

The line-oriented form imports that schema and gives each adapter one row. [`.dbvl` source](examples/data-briev/adapters.dbvl)

![Line-oriented Data Briev with a schema import and three adapter rows](assets/screenshots/data-lines.png)

A short assembly definition writes the Briev banner over a RISC-V UART. [`.bad` source](examples/bad/boot_plus_rv64.bad#L7-L17)

![Briev Assembly Dialect defining a UART banner](assets/screenshots/assembly-banner.png)

The compiler can write a program’s syntax tree as parenthesized text. Here’s the node from the first screenshot after parsing. [`.beast` format](docs/architecture/ir-layers-and-naming.md)

![Beast parser snapshot showing the node's contract and macro call](assets/screenshots/beast-tree.png)

`.beastpack` stores a compressed syntax tree in a binary container. The hex view shows its header and the first bytes of the compressed data. [`.beastpack` format](docs/architecture/ir-layers-and-naming.md)

![Beastpack hex view with the format signature, header fields and compressed data tinted separately](assets/screenshots/beastpack-hex.png)

Two other [dotted profiles](spec/SPEC.md#32-dotted-profiles) keep the base syntax. `.s.bv` asks for stricter verification. `.b.bv` explicitly requests bare-metal code generation. [Strict source](examples/strict_demo.s.bv) · [Bare-metal source](examples/hello_rv64.b.bv#L15-L24)

![Strict Briev example with a guarded node and pointer operations](assets/screenshots/strict-node.png)

![Bare-metal Briev writing a string directly to a RISC-V UART](assets/screenshots/bare-uart.png)

## Benchmarks

Measured against the equivalent C program on the same machine, same geometry, via
`bash benchmarks/build_and_bench.sh --runtime`. Every row is a real run — losses
included — and the table is generated from the results file, never edited by hand.

<!-- BENCH:START -->
| Benchmark | Briev | C | Ratio | Reproduced by |
|---|---|---|---|---|
| ring_buffer | 0.0434s | 0.0869s | 0.50x | Briev | MATCH |
| float_math | 0.0613s | 0.0638s | 0.96x | Briev | MATCH |
| float_math_nonzero | 0.1449s | 0.1424s | 1.02x | C | MATCH |
| sparse_dispatch | 0.0748s | 0.0427s | 1.75x | C | MATCH |
| print_loop | 0.0426s | 0.0468s | 0.91x | Briev | MATCH |
| nbody_newton | 11.5491s | 5.6695s | 2.04x | C | MATCH |
| nbody_newton_accel | TIMEOUT | TIMEOUT | N/A | TIMEOUT | SKIP |
| nbody_sqrt | 2.6783s | 2.6990s | 0.99x | Briev | MATCH |
| nbody_sqrt_idio | 3.0789s | 2.8016s | 1.10x | C | MATCH |
| fasta | 0.2007s | 0.2817s | 0.71x | Briev | MATCH |
| fannkuch_redux | 0.0559s | 0.0707s | 0.79x | Briev | MATCH |
| mandelbrot | 0.6786s | 0.6240s | 1.09x | C | MATCH |
| kalman_filter_runtime | 0.4128s | 0.1625s | 2.54x | C | MATCH |
| knucleotide | 0.1799s | 0.2289s | 0.79x | Briev | MATCH |
| cancel_math | 0.0537s | 0.0543s | 0.99x | Briev | MATCH |
| bit_clear | 0.0006s | 0.0005s | 1.20x | C | MATCH |
| queue_drain | 0.0294s | 0.0401s | 0.73x | Briev | MATCH |
| queue_drain_sym | 0.0372s | 0.0448s | 0.83x | Briev | MATCH |
| queue_drain_idio | 0.0000s | 0.0480s | Briev wins (O(1) fold)x | Briev | MATCH |
| stack_push_pop | 0.0190s | 0.0787s | 0.24x | Briev | MATCH |
| interval_step | 0.0628s | 0.0705s | 0.89x | Briev | MATCH |
| telemetry_stream | 0.1279s | 0.1762s | 0.73x | Briev | MATCH |
| pid_control | 0.3100s | 0.3030s | 1.02x | C | MATCH |
| matrix_pipeline | 0.2491s | 0.5033s | 0.49x | Briev | MATCH |
| accumulator_flush | 0.0981s | 0.1105s | 0.89x | Briev | MATCH |
| sweep_sparse | 0.1777s | 0.1345s | 1.32x | C | MATCH |
| sweep_mid | 0.1496s | 0.2781s | 0.54x | Briev | MATCH |
| sweep_dense | 0.2998s | 0.3730s | 0.80x | Briev | MATCH |
| sweep_arr | 0.3313s | 0.3593s | 0.92x | Briev | MATCH |
| series_converge | 0.0008s | 0.0005s | 1.60x | C | MATCH |
| global_lifetime | 0.0367s | 0.0525s | 0.70x | Briev | MATCH |
| deep_recursion | 0.0000s | 0.0000s | N/Ax | — | MATCH |
| arena_churn | 0.0310s | 0.0820s | 0.38x | Briev | MATCH |
| linked_list | 0.9156s | 1.8711s | 0.49x | Briev | MATCH |
| hash_ops | 0.9392s | 0.8032s | 1.17x | C | MATCH |
| hash_ops_idio | 2.0111s | 0.7290s | 2.76x | C | MATCH |
| enemy_swarm | 0.0983s | 0.0998s | 0.98x | Briev | MATCH |
| recommender | 0.0102s | 0.0081s | 1.26x | C | MATCH |
| ws_frame | 0.0149s | 0.0200s | 0.74x | Briev | MATCH |
| fsm_dispatch | 0.1319s | 0.1516s | 0.87x | Briev | MATCH |
| arena_bump | 0.5713s | 0.0735s | 7.77x | C | MATCH |
| spsc_ring | 0.1712s | 0.0676s | 2.53x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |

Run: 2026-12-13T09:34:09+01:00 at commit `f72ce9704` on Intel(R) Xeon(R) CPU E5-1620 v4 @ 3.50GHz; 1 (`BENCH_REPS=1`) repetitions, `BOUND=50000000 (the harness default)`. Method and the full table: `benchmarks/results/2026-12-13-runtime-suite.md`. Generated by `scripts/readme_benchmarks.py` — do not edit by hand.
<!-- BENCH:END -->

## Where the project stands

I’m currently working on getting native Briev (`.bv`) and Rendered Briev (`.rbv`) stable. The [native release checklist](docs/plans/2026-11-29-124349-native-linux-release-qualification.md) records what works from the unpacked compiler and what still needs fixing. The [web readiness report](docs/plans/2026-11-29-114936-native-web-readiness-and-artifacts.md) covers the browser checks.

The same design is being explored for GPU kernels (`.abv`), electronics (`.ebv`), and silicon (`.sbv`). A square is a square whether it’s drawn in the sand or forged in steel. How much of a program survives that change of material? That’s the part I’m still finding out. If you’re here to write a program, start with the [tutorial](learn-briev/00-welcome.md) or browse the [examples](examples).

## A note on authorship

I’m Randy Smits-Schreuder Goedheijt. The language design is mine. A lot of the compiler implementation was done with LLMs, and I use tests and manual checks to see whether the compiler actually does what I asked for. That also explains the veritable library of Markdown in this repository. When a tool keeps trying to turn your language into one it already knows, it helps to have the decision written down somewhere.

Otto Westerlund has contributed to the compiler, networking libraries and browser support, among other things. His [contribution record](docs/contributors/otto-westerlund.md) and the [authors list](AUTHORS.md) give the details.

If you’ve gotten this far, I thank you for reading, and I hope you will have enjoyed your *Briev* time here so far.

Regards,

**Randy**

The compiler is licensed under Apache-2.0 with the LLVM exception. See the [license](LICENSE) and [notice](NOTICE) for the terms, including the compiled-output exception.
