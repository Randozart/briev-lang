# Policy annotations in Briev

**Design proposal · 30 December 2026 · Staged**

A firmware build may need a small image, a fast decoder and evidence
that the interrupt handler never allocates. The programmer knows these
priorities. The compiler knows which implementations are legal, which
are available on the target and what it can prove.

```briev
#!compact
#!strict

#throughput
defn decode(x: Int) -> Int {
    x * 2
}

#prove_no_allocation
#stack_budget(256)
defn sample(x: Int) -> Int {
    x
}
```

Here the root prefers small code throughout its dependency graph. The
decoder has a different objective. The two requirements on `sample`
must be established independently. A compiler that can prove neither
must explain both limits on its evidence. Nothing requests a particular
instruction, storage class or calling sequence.

The [SPEC](../../spec/SPEC.md#26-policy-annotations-staged) owns the
language contract. Examples here illustrate proposed vocabulary. The
native frontend supports the contract gate below. The explanation view remains staged. The approved design includes **both
project-defined DBV policies and policies written in Briev itself**.

## Native library subset · 30 December 2026

The [parser](../../src/parser/policies.rs) owns declaration traversal and the temporary contract marker. Native inheritance uses the same traversal. The browser kernel can compile the parser without loading project registries.

[PolicyRegistry](../../src/policy.rs) accepts this complete input through
`parse`. Call `check_program` with resolved items, a universe and a list
of selected names. This applies requirements across that entire synchronous
type check. Remove the Default group for explicit selection only.

```dbv
as Policy { reviewBuild: declaration; accumulate; };
as Setting { > reviewBuild; verification; contract_gate; deny; };
as Default { > reviewBuild; };
```

`contract_gate` rejects unproven or refuted call preconditions and explicit
`check` statements handled by the existing checker. It makes no claim
about other obligations. Selections and defaults combine by union. No
selection can relax the caller's gate. Names are case-sensitive. Unknown
references, duplicate declarations, missing settings, imports, custom
schemas and unsupported settings fail. The [tests](../../tests/policy_registry.rs)
exercise renaming and scope restoration. The broader examples below
remain design examples.

## Try a verification policy

Create a directory named `review` with `policies.dbv` containing the two
groups below. The names are yours to choose.

```dbv
as Policy { reviewBuild: declaration; accumulate; };
as Setting { > reviewBuild; verification; contract_gate; deny; };
```

Save this as `example.bv`. The header applies to the whole compilation.
Remove the header to keep just the declaration requirement. Repeating
the same requirement adds no further obligation.

```briev
#!reviewBuild
#reviewBuild
defn double(x: Int) -> Int { term x * 2; };
node start [beginprogram][true] { endprogram double(2); };
```

```sh
BRIEV_CONFIG_DIR=review brievc check example.bv
BRIEV_CONFIG_DIR=review brievc build --llvm --out out example.bv
brievc fmt example.bv --stdout
```

The native frontend reads `policies.dbv` from the selected configuration
directory. Explicit build options take precedence over `BRIEV_CONFIG_DIR`,
then the project and user profile rules apply. With no selected profile
the fallback is `config/policies.dbv` in the invocation directory. The
registry is read anew for each compilation. Unregistered annotations fail.
Formatting preserves names and placement independently of the registry.

The supported local targets are top-level defn, txn and node declarations,
including exported callables. Top-level cells and objects with callable
members also accept a prefix. An [object policy](../plans/2026-12-31-121319-checked-constants-methods-policies.md) covers
definitions, transactions, nodes and operator bodies. Imported objects
are checked under the accumulated header requirements and their own
prefix. Formatting keeps the original file when an object with members
also contains operator bindings or component clauses the canonical printer
cannot yet reproduce. For example, `#reviewBuild cell Meter { ... };` checks
each member definition and transaction under the requirement. Siblings
retain the ambient policy. A cell with no callable members is rejected
as a local target. Only zero-argument requirements are accepted.
The checker applies a local requirement while checking that body. A root
header or DBV default covers the whole typed boundary. An imported header
covers callable bodies in its module and transitive source imports.
The resolver records edges on fresh imports, exact hits and canonical
aliases. It propagates requirements after resolution, before dropping
origin information. An incoming strict edge can therefore strengthen a
shared module even if another branch imported it first. No requirement
flows back to a caller or unrelated sibling.

Local and inherited contract gates share one temporary marker per callable,
including when a shared import receives multiple strict paths.
Temporary markers follow the callable through renaming and checking.
They are removed before final HIR and scheduling. A policy-aware parse
bypasses cross-revision raw parse reuse. The native fixture key includes
the registry. Other dialect-specific pipelines, independently compiled
accelerator modules, generated declarations without a surviving origin,
parameterized settings and general member annotations remain unqualified.
The existing default can already be strict. Tests use a permissive ambient
gate to demonstrate the additional rejection.

## 1. What a policy can decide

| Form | Question it answers | Consequence |
|---|---|---|
| Strategy keyword | Which observable property must be preserved? | Constrains legal execution or representation |
| Ambiguity keyword | What intent is missing from the program? | Supplies an author decision the compiler cannot infer |
| Contract | What may a caller rely on? | Establishes an obligation and, with appropriate evidence, a usable fact |
| Policy preference | Which tradeoff matters here? | Ranks already legal alternatives |
| Policy requirement | What must this build establish? | Rejects an unqualified build |
| Reporting policy | What should the compiler explain? | Selects evidence or diagnostics |
| Interface policy | Which explicit external boundary should the build produce? | Requests a checked adapter or artifact through an authorized provider |

Policies direct the compiler. They cannot change the meaning of Briev
operations. A bare program still deserves the best justified default.
A policy may prioritize a smaller image over higher steady-state throughput.
If adding a policy wins at the same objective with identical constraints,
investigate the default.

A registry must reject a setting that forces vectorization, inlining,
unrolling, GPU dispatch, a stack slot or a layout. Renaming such a setting
`fast` changes nothing. No annotation can imply `seq`, `vol`, `pack`,
`approx`, a concurrency classification, a lifetime decision or an axiom.
A faster result may never depend on silently changing rounding, failure,
termination, I/O order or ownership. These limits apply inside composites
and plugins too.

## 2. Reading the source

| Spelling | Scope |
|---|---|
| `#!predictable` | Compilation default at the root, module default in a dependency |
| `#compact` | The next declaration and its applicable nested declarations |
| `#proof_budget(BASE * 4)` | A declaration policy with a compile-time argument |
| `#!proof_budget(4096)` | A default with the same argument rules |
| `#defer_to_flag(optimization)` | Example policy for an import edge |

Use `snake_case` for user vocabulary. `camelCase` is permitted. Lookup is
case-sensitive. Policy names come from declarations or the selected
registry. Compiler-owned `#Link<name>`, `#Lh`, `#Rh`, `#Self` and
`PascalCase#()` keep their established meanings. The new prefix has a
declaration context. It neither revives `#pragma` nor introduces a general
attribute grammar. An annotation is complete without a semicolon.

A header contains defaults before ordinary declarations and imports.
A stack of local annotations attaches to one declaration, including its
modifiers. A dangling annotation is an error. Reordering independent
annotations must preserve the outcome. A repeated identical setting
coalesces while retaining both source locations.

```briev
#!predictable

#diagnostic
let buffer: Int[1024];

#document_layout
struct Packet {
    header: Int32;
    payload: Int8[32];
}

#compact
obj Controller {
    value: Int;

    #latency
    defn read(self) -> Int {
        value
    }
}
```

All declaration kinds are eligible, including imports, bindings, arrays,
constants, types, fields, objects, members, functions, transactions, nodes
and compile-time declarations. Applicability belongs to the setting and
scope. A local annotation with no applicable consumer is an error. A
default applies only to eligible descendants. A binding report may show
that a value was eliminated. A type report can list different physical
representations for different uses. Requesting the report must never
materialize the value. Arbitrary expressions and statements do not acquire
annotation syntax by association.

## 3. Inheritance across files

The compilation root is an input to the build. No callable name selects it.
Resolve module instances before combining policies. Use resolved identity,
including environment substitutions where applicable, rather than a path
spelling, alias or traversal order.

```briev
#!compact
#!predictable

#defer_to_flag(optimization)
import "./graphics.bv";

#override_flag(optimization)
import "./storage.bv";
```

Suppose both modules declare `#!throughput`. Graphics receives throughput
and storage receives compact. Both inherit predictability. If storage also
declares `#!strict`, it retains strict checking. Neither module changes
its importer or its sibling. A local `#latency` on a storage member can
still refine its inherited objective. An import override governs the
incoming module default, not every local preference beneath it.

### Resolution algorithm

1. Establish the language and target invariants, project restrictions
   and authorized providers. Apply configured preferences, then invocation
   preferences. A mandatory restriction remains binding throughout.
2. Apply root header policies. Propagate the resulting defaults down
   resolved import edges. A module header refines applicable categories
   within that module and its outgoing edges. Follow lexical containment
   for declarations. Never chase dynamic calls to choose a policy.
3. For each category, combine compatible settings. A more local preference
   normally wins. An override on an edge prefers the importing side where
   both supplied a value. Deferral prefers the imported side. A sole value
   survives either choice. A registered rule can instead require explicit
   resolution. Edge annotations refine the importing module's header rule.
4. Combine requirements by conjunction. Two upper bounds imply the
   tighter bound. Contradictions fail. No choice of preference can
   relax a requirement. A proof search budget is an effort setting, not
   the property to establish. Reject incompatible assignments at equal
   precedence and opposing resolution instructions for the same category.
5. For a shared module, gather all incoming defaults before selecting its
   effective policy. Coalesce equal values, preserve all obligations and
   honor a common local decision allowed by all paths. If distinct values
   still compete, diagnose both paths and require a common choice. Never
   pick the first path or let a library manufacture another module instance
   merely to avoid a conflict.

```text
application   compact
  graphics    throughput
    arithmetic
  storage     compact
    arithmetic
```

If both edges defer and arithmetic declares its own objective, that
objective resolves the diamond. Without a local decision, two inherited
objectives conflict. If an edge insists on compact, an incompatible
insistence on throughput from another edge is an error. Point to both
imports and suggest a common objective or deferral. Reversed import order,
re-exports and aliases must give the same answer.

A single declaration in a module instance has one effective policy.
Inlining and specialization may generate multiple legal realizations.
They must preserve applicable requirements and external interfaces. A
caller seeking throughput cannot remove a callee's required proof.
A transitive resource requirement includes reachable work according to
its declared measurement scope, even across a module boundary.

## 4. A registry that projects can maintain

Use `config/policies.dbv` as the proposed external registry. This follows
the human-edited [axiom configuration](../../config/axioms.dbv) and the
keyed and positional records in [metadata vocabulary](../../config/meta-vocab.dbv).
A generated flat index may use DBVL. It has no independent authority.

This small DBV example illustrates the data model. It defines a parameter,
two combinations of settings and a default. The schema and row names are
illustrative. No file is installed by this proposal.

```dbv
schema Policy (name) {
    name: String;
    scope: String;
    resolution: String;
};

schema Setting {
    policy: String;
    category: String;
    setting: String;
    value: String;
};

schema Parameter {
    policy: String;
    name: String;
    ty: String;
    minimum: Int;
    maximum: Int;
    fallback: Int;
};

schema Default {
    policy: String;
};

as Policy {
    compact: declaration; local;
    throughput: declaration; local;
    predictable: declaration; inherit;
    strict: declaration; accumulate;
    proof_budget: declaration; local;
};

as Setting {
    > compact; optimization; cost_model; size;
    > throughput; optimization; cost_model; throughput;
    > predictable; build; reproducible; true;
    > predictable; timing; variance; low;
    > strict; verification; unproven_contracts; deny;
    > strict; authority; axioms; deny;
    > proof_budget; effort; proof_steps; "$steps";
};

as Parameter {
    > proof_budget; steps; Int; 1; 65536; 4096;
};

as Default {
    > predictable;
};
```

The example uses string cells for serialized values. The loader must
convert each value against the selected setting's actual type before use.
The quoted parameter reference represents a binding, never text spliced
into a command line. A complete record needs the following information.

| Record | Required information |
|---|---|
| Setting descriptor | Stable identity, type, legal values, category, authority, supported scopes and targets, merge rule, consumer, latest decision point |
| Policy | User name, parameter schema, applicability, composition, per-category resolution and source location |
| Parameter | Type, position, optional default, constraints and binding to settings |
| Provider | Registered identity, version, capabilities, accepted settings and produced artifacts |
| Defaults | Project or invocation origin, selected policies and any mandatory restrictions |

A policy can include other policies. For example, `firmware` can combine
`compact` and `predictable`, and `production` can combine `throughput`
and `auditable`. Expand recursively with cycle detection and bounded work.
Validate the expansion as a whole. A composite cannot gain authority by
crossing categories. Compiler switches and policies can share typed setting
descriptors. Raw argument strings, executable paths and arbitrary shell
commands have no place in a policy definition.

## 5. Policies defined in Briev

Authors can use existing metaprogramming to compute and compose policies.
DBV supplies the external registry, allowed settings, provider registrations
and defaults. Source definitions participate in ordinary module visibility
and explicit imports. A dependency cannot replace a project's registration
by defining the same name. Require unique resolution at every use.

A possible spelling uses a compile-time function returning a policy value.
The following example illustrates the agreed capability. The exact result
type, constructors and export spelling still need grammar review.

```briev
$defn firmware(scale: Expr) -> Policy {
    term combine!(compact!(), predictable!(), proof_budget!(scale * 1024));
}

#firmware(4)
defn encode(x: Int) -> Int {
    x * 2
}
```

In this sketch the helpers are explicitly bound compile-time components.
There is no implicit macro for each policy and no intrinsic named
`firmware`. The output is typed policy data. The compiler checks it using
the same rules as DBV, including parameter ranges and authorization.
An ordinary function does not become an annotation by sharing a name.

A source policy may use compile-time constants, pure arithmetic, bounded
composition and declared inputs. Reuse existing evaluation and hygiene.
At a use, bind arguments once in the caller's compile-time environment.
Resolve helpers in the defining environment. Reject runtime operands,
unknown names, ambiguous registrations, invalid defaults, cycles across
source and DBV, nonconvergence and exhausted evaluation limits.

A declaration that uses a source policy may depend on its result. The
policy itself must be resolved independently of that result. For example,
asking for the chosen stack size to compute the policy that chooses the
implementation is circular. Set a limit early and check actual stack
usage later. No policy can raise its own evaluation budget, load a plugin,
rewrite search roots or change how its own source was parsed.

## 6. Parameters, predictability and evidence

```briev
$const BASE_BUDGET = 1024;

#proof_budget(BASE_BUDGET * 4)
#prove_no_allocation
defn double(x: Int) -> Int {
    x * 2
}
```

The example requests 4096 search steps and a successful allocation check.
If proof search exhausts that budget, the requirement remains unmet.
A timeout or an unsupported target cannot turn unknown into proven.

| Illustrative name | Compiler decision | What it cannot establish by itself |
|---|---|---|
| `compact`, `throughput`, `latency` | Rank alternatives by size, rate or response time | A particular transformation is legal |
| `predictable` | Prefer reproducible builds and lower runtime variance | Fixed execution order or a worst-case deadline |
| `proof_budget(n)`, `proof_timeout(n)` | Limit search effort in declared units | Truth of a contract |
| `strict`, `deny_axioms` | Tighten acceptance of unknown or trusted results | A missing proof |
| `require_termination`, `bounded_execution` | Demand evidence about reachable execution | A bound inferred from a sample |
| `stack_budget(n)`, `size_budget(n)` | Check an upper bound with a declared unit and scope | A bound on unmeasured helpers or targets |
| `diagnostic_level(n)`, `auditable`, `document_layout` | Produce selected reports | Permission to remove mandatory diagnostics or pin storage |

Define units, exact quantity, scope, treatment of callees and required
evidence in each descriptor. Distinguish logical allocation effects from
physical heap activity after lowering. Distinguish a reproducible build
from predictable scheduling. A deadline needs a clock model, target and
valid upper bound. An unknown foreign call can make a transitive guarantee
unprovable. Explain the missing evidence and how to supply it.

A contract is part of a callable's interface. A policy can demand that
a contract be proved, but the demand adds no promise a caller can assume.
A discharged proof remains available to legitimate consumers under its
actual premises. A compile-time law such as `$hold` retains its existing
meaning and revalidation rules.

## 7. External interfaces and providers

```briev
#c_abi
defn double(x: Int32) -> Int32 {
    x * 2
}
```

An explicit interface request could produce a checked C entry point for
this declaration. A project might define `#!c_library` to apply the same
boundary rule to its existing exports and request a header. A provider
must state whether it selects a calling convention, emits wrappers,
checks representability, maps symbol names or generates headers. Those
are distinct capabilities. The registry must also state which boundaries
are selected. No default can silently expose private declarations.

Check names, collisions, widths, layout, calling convention, ownership,
error handling and target support. Reject an unrepresentable type or
use a declared conversion whose correctness is verified. Preserve internal
layout freedom and all explicit pins. A separately built library cannot
be presumed to meet a new requirement without compatible evidence.

Only explicitly authorized providers may participate. A dependency can
request an allowed service. It cannot install one, add privileges, export
another module's private declarations or replace an existing ABI.
An interface policy is an explicit request for a build artifact. An
ordinary preference has no such authority.

## 8. Stages, HIR and incremental compilation

Use the portable milestones of [SPEC §18.3](../../spec/SPEC.md#183-stages).
No new public stage or fixed compiler implementation order is needed.

| Earliest relevant information | Work |
|---|---|
| Source and parsed declarations | Load authorized external inputs, preserve syntax, arguments, spans and attachment |
| Resolved names | Bind definitions, instances, import edges and independent constants |
| Typed inputs | Check applicable typed parameters and normalize settings before affected decisions |
| Checked obligations | Establish mandatory semantic checks and record unresolved later physical obligations |
| Realized representation | Recheck physical properties after specialization, helper insertion and lowering |
| Produced artifacts | Validate requested artifact properties before declaring the build successful |

A setting must be known before its consumer acts. Late evidence is a
check on the selected realization. If it fails, reject the requested
build. Do not describe a partial artifact as qualified. A compiler may
try another legal implementation before reporting failure.

Attach normalized settings and provenance to checked declaration and
module-instance identities. Keep the requested policy separate from the
chosen implementation and the proof record. Backends receive validated
decisions. They never dispatch on `compact`, `firmware` or any project name.

| Change | Minimum affected work |
|---|---|
| Description or spelling only, same normalized settings | Refresh lookup, diagnostics and provenance |
| Reporting level only | Refresh reports and relevant acceptance diagnostics |
| Cost objective | Reconsider affected realizations, inlined callers and physical checks |
| Proof limit or acceptance rule | Revalidate affected proof outcomes, build verdicts and proof consumers |
| Source policy body, default, argument or resolved import | Re-evaluate the definition and its dependents, including previously absent candidates |
| Provider, target or ABI | Recheck boundaries, layout, dependent calls, wrappers and generated artifacts |

Use normalized outputs to decide what downstream work can survive.
Record definitions, provider versions, failed lookups, environment inputs
and revision identities. Two aliases producing equal settings may share
eligible work. Both still need accurate explanations. The current
[typing session](incremental-compilation.md) cannot authorize policy
reuse or persisted proofs. Use a fresh session when configuration changes.

## 9. Explaining a decision

Use the existing staged explanation command design. For example,
`brievc explain application.bv --policies` could report the following.

```text
graphics.decode
  optimization  throughput   graphics.bv:1
    inherited   compact      application.bv:1
    resolution  deferred     application.bv:4
  timing        low variance application.bv:2
  requirement   no heap      graphics.bv:8
    outcome     unknown      foreign callee has no allocation summary
```

Text and JSON should identify the declaration, module instance, category,
evaluated argument values, origins, losing settings, merge rule, selected
consumer, decision, evidence and unresolved work. A conflict names both
sites. An unsupported request names the target and an available remedy.
An unknown name suggests visible policies. A failed limit names the
measured quantity, units and witness or missing premise.

Compiler explanations are the initial inspection surface. Whether source
reflection should expose policy values remains open. Allowing ordinary
runtime logic to branch on a preference could make an optimization option
part of observable semantics.

## 10. Delivery and rejection criteria

1. Validate structured DBV, typed descriptors and composition. Prove a
   renamed project policy works without any compiler change. Reject a
   disguised directive that forces a transformation.
2. Preserve annotated syntax through parsing, formatting, highlighting,
   vocabulary and language-server tools. Pin all existing hash forms.
3. Resolve source-defined policy values and arguments with bounded
   evaluation. Test mixed cycles, private names, imports, invalid defaults
   and policies that attempt to modify their own evaluation.
4. Resolve roots, modules, declarations and import edges. Compare reversed
   diamonds, aliases, independent instances and incompatible requirements.
5. Carry normalized HIR facts through real consumers. Exercise at least
   one preference, report and additional requirement. Force an unknown
   proof and an unsupported interface. Confirm rejection for the right reason.
6. Compare cold and incremental explanations, effective settings, diagnostics,
   native output and boundary artifacts after each input change. Include
   no-policy controls and check that no source name triggers a backend path.

The exact source constructor API, registry packaging and initial provider
inventory remain design work. The ability to define policies in Briev,
their validation and the boundary on their authority are settled.
