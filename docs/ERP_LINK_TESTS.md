# ERP link tests

How the editor-ERP link is checked.

## Automatic (every branch check)

- The contract schemas in `crates/io/contract/schemas` are the same files as in the ERP module
  repository (`contract/schemas`); `crates/io/contract/SOURCE` names their commit.
- `cargo test -p ddc-link --features mock-erp` runs the editor's real client against the in-process
  mock ERP. The mock validates every answer against the schema (`ddc-element-status/1`, `ddc-impact/1`,
  lock, revision view), so a client change that breaks the contract fails here.
- The ERP module repository runs the same schemas against its real endpoints in its own pytest
  suite (`contract/tests`, `erp-module/tests/test_element_status.py`).
- `branch-check.yml` runs the mock-ERP tests whenever `ddc-link` is tested.

## Live end-to-end (by hand)

`erp-e2e.yml` boots a real ERP with the design module, publishes and accepts a revision, sets up
estimate and schedule, and runs `crates/link/tests/erp_live.rs` (the editor client) against it.
It needs the repository secret `ERP_LINK_REPO_TOKEN` (read access to the ERP module repository).
Without the secret the run ends with a notice and does nothing.

On a computer with both checkouts the same test runs as
`pytest tools/e2e/test_75_element_status.py` in the ERP module repository with
`DDC_LINK_CLIENT=1` and `DDC_EDITOR_DIR=<editor checkout>`.
