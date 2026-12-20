<!-- ===----------------------------------------------------------------------=== -->
<!-- SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception -->
<!-- ===----------------------------------------------------------------------=== -->

# Checked test profile

Set `BRIEV_CHECKED_PROFILE=1` to opt the **quick** and **verifier** gate runs
into the custom `checked` Cargo profile:

```sh
BRIEV_CHECKED_PROFILE=1 scripts/gate.sh quick
BRIEV_CHECKED_PROFILE=1 scripts/gate.sh verifier
```

Supported usage is limited to those quick and verifier runs. The setting only
selects the Cargo build profile used by the existing commands; it does not
change suite or test selection. Unset it, or set it to any value other than
`1`, to use the normal profile.

`checked` inherits `test`, uses `opt-level = 1`, keeps debug assertions and
overflow checks enabled, and emits limited debug information. No performance
claim is made for this profile.
