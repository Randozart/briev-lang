---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T21:36:28+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f537c07745e5da01aa12dc6a645d11cde7045f55"
supersedes: []
superseded_by: []
related: ["2026-12-26-160023-native-guard-shadowing.md", "2026-12-26-205955-native-stability-guard-contract-and-application.md"]
---

# guard-declaration-identity

## Purpose

Give the checker and native lowering a shared lexical binding identity for guarded bodies.

## Approach and alternatives

Resolve each local declaration after its initializer. Carry declaration identities to checker and operator elaborator and preserve them when projecting to HIR. Join continuing edge values and possible moves independently from restoring lexical scope. Avoid whole-environment restoration because it revives stale values and ownership.

A generated-name rewrite would have to preserve diagnostics and reflection. A table attached only during final HIR lowering is too late for the current checker and elaborator.

## Scope and documentation

Cover source lookup, flow joins, HIR declaration provenance and both native emission settings. Update the HIR authority document once the consumer path changes.

## Verification

- Enable the four guarded binding controls once checker and native storage agree. Add controls for outer consumption before shadow, consumption of only a shadow, conditional revival of a consumed outer binding and different typed nested shadows. Run emitted IR verification and compare native and interpreter paths.

## Results and evidence

The two new ownership baselines below reproduce on the saved release compiler. Four existing acceptance tests remain ignored pending the implementation.

## Change history

- 2026-12-26T21:36:28+01:00 — Plan created before implementation.

## Frontend integration findings

The existing guard join works in terms of expression names and does not
carry lexical identities. The output HIR is built after the AST checker
and operator elaboration. A side table created only during final HIR
lowering cannot fix the earlier lookups. Build the resolver before the
two frontend walks and carry its decisions across elaboration, or
establish an earlier typed representation that both walks can consume.
A source rewrite to generated variable names would also require preserving
source diagnostics, reflection and name-dependent language constructs.

Kintsugi separated the declaration snapshot from the edge state.
DeepSeek proposed a shared declaration table and supplied the
initializer, outer write, scope exit and possible move controls.
Neither proposal includes a repository-ready patch. Keep the four
existing ignored tests as acceptance criteria. The architecture record
is [HIR authority](../architecture/hir-authority.md).

The primary scope is checker and elaborator lookup, HIR binding provenance
and both native emission settings. An initializer that resolves to its
own newly declared binding falsifies the shared identity implementation.
Collect evidence in the local Briev guard-region cache.

## Ownership baseline

On f537c0774, the release checker accepts this program even though the
skipped path reads a consumed binding.

```briev
defn sample(flag: Bool, a: Int, b: Int) -> Int {
    a ~= b;
    when flag {
        b = 5;
    };
    term b;
}
```

It rejects the following programme as a read of a consumed value even
though the consumed binding was local to the guard.

```briev
defn sample(flag: Bool, a: Int, b: Int) -> Int {
    when flag {
        let b: Int = 5;
        a ~= b;
    };
    term b;
}
```

The pair distinguishes a possible move on an incoming edge from a
move belonging to a different lexical declaration.

Use the existing HIR `HirValueKey` and expression-use version table as the
downstream reference. The fact layer already pushes a new name scope and
joins changed outer versions at a guarded edge. Bring lookup into agreement
with that mechanism and test the identity of the initializer, first write,
shadow and tail use. Storage selection also needs that identity when the
legacy AST emitter serves as the fallback.
