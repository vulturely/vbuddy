# Shared dependency snapshots

Source: https://github.com/swavan/vulture/tree/0f7954ca6fbf133961eaaccaa1bd0c22614af99d

`vulture-chat-crypto` is an unmodified snapshot of `crates/vulture-chat-crypto` from this revision. It is shared protocol cryptography required by the device relay, not an application or server copy. Vulture remains its upstream owner. No Vulture checkout or network Git dependency is required to build vbuddy.

`../contracts/vulture-server` contains only the three device-facing protobuf contracts (`robot`, `fambuddy_relay`, `fambuddy_registry`) from the same revision. The former `fambuddy_ai` contract was removed: family AI keys never reach Vulture, so FamBuddy either answers with its own provider or receives answers from a parent device over the local gateway. Vulture owns these cloud contracts. vbuddy owns `crates/fambuddy/proto` (the local gateway contract); Vulture vendors that contract for its parent client.

To update a snapshot, select an exact reviewed upstream commit, copy only tracked files, update this provenance and run the complete verification gates in both repositories. Keep protobuf packages, field numbers and RPC paths stable. Coordinate incompatible changes before rollout; do not silently update device cryptography independently of the parent client.

## swavan-license-protocol

Source: swavan/sap (private) at commit `57251dd7162d9de274e45fb7b6c83d6a1be54fd0`, `crates/license-protocol`.

`swavan-license-protocol` is an unmodified snapshot of the Swavan App Platform (SAP) license verifier, licensed under AGPL-3.0 like the rest of SAP (its `LICENSE` is SAP's root license; the `license = "MIT"` line in its `Cargo.toml` is kept byte-identical to upstream but the owner has confirmed AGPL-3.0 applies). The hub uses it only to verify FamBuddy licenses offline with SAP's pinned FamBuddy public key; see `docs/licensing.md`. SAP remains its upstream owner. Update it the same way: an exact reviewed SAP commit, tracked files only, this provenance updated and the full verification run.
