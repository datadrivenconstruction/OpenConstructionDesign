# Norm packs

Schema: `pack.schema.json`; checker: `crates/model/src/checks/norm_pack.rs`.

## Texts
Rule `text` (and dim `text`) holds English only. Translations live in the UI locale bundles
`crates/ui/data/i18n/<locale>/norm_rules.json` under `norm_rule.<rule id>` and
`norm_dim.<pack>.<dim key>`; a missing one falls back to English. Inline `<locale>` entries
in a user pack still load and win over the bundle.

## Reference key set
The `de` pack is the reference: every key and rule it owns must appear in a full pack
(`FULL_PACKS` in `norm_pack_tests.rs`) as a number, as `"unlimited": true` (the source sets no
limit) or as `"na": true` with the reason in `note` (the country has no such key).
