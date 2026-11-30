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

Suppose I want a counter to print the numbers one through three. I know what the state looks like when I start, when another increment makes sense, and where I want to end up. In Briev I can write those things down directly.

```briev
let count: Int = 0;

node increment [count < 3][count == 3] {
    count = count + 1;
    println!(count);
    term;
};
```

The first pair of brackets says when the node can fire. The second gives its goal. After the first increment, `count` is one. That is a perfectly good intermediate state. `term;` ends that firing, and the node is eligible to fire again. At three, the goal holds and the guard is false.

That distinction matters to me. A contract like `[count == 3]` would be wrong if it meant “every increment produces three.” Here it tells you where the work is going. For the details of what the compiler can prove today, see the [language specification](spec/SPEC.md). For why I wanted to write programs this way in the first place, see [Topology over Timing](PRAXIS.md).

### Two more Briev programs

`$defn` defines a compile-time composite. Here, `aligned_size!(4)` expands where it’s called and gives the node a value. [Native source](examples/syntax/meta/val-composite.bv#L8-L18)

![A Briev Dark source capture showing the aligned_size compile-time declaration and its call inside a node](assets/screenshots/native-composite.png)

In Rendered Briev, the counter’s markup binds its text to `count` and its buttons to transactions on the same object. [Rendered Briev source](examples/counter.rbv#L24-L31)

![A Briev Dark source capture showing the Counter view with a count binding and increment, decrement and reset buttons](assets/screenshots/rendered-counter.png)

## Try it

The commands below were tested on Linux. For a fresh checkout, the [CI setup](.github/actions/compiler-tools/action.yml) lists the Rust, LLVM and solver tools used to build and test the compiler.

Save the first counter example as `counter.bv` in the repository root, then run it.

```sh
cargo build --release --bin brievc
./target/release/brievc build counter.bv --out target/demo/native
./target/demo/native/counter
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

Use the native counter saved above to generate a Mermaid diagram.

```sh
./target/release/brievc mermaid counter.bv > counter.mmd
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

## Language variants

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
