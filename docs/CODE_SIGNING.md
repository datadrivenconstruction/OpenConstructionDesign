# Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/).

## What is signed

Only the Windows release files of OpenConstructionDesign published on the
[releases page](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases):
`ddc-app.exe`, `ddc.exe` and the `*-setup.exe` installer. They are built from the public source of
this repository by the [release workflow](../.github/workflows/release.yml) on GitHub-hosted
runners, then submitted to SignPath. No file built outside GitHub Actions is ever signed.
Third-party components are not signed separately; they are compiled into our binaries from the
sources listed in [THIRD_PARTY_LICENSES.txt](../THIRD_PARTY_LICENSES.txt).

## Team roles

All members use multi-factor authentication on GitHub and SignPath.

| Role | Who | Duty |
|---|---|---|
| Committers and reviewers | <!-- OWNER: fill in, e.g. [members](https://github.com/orgs/datadrivenconstruction/people) --> TBD | Write code; every change from outside contributors is reviewed before merge. |
| Approvers | <!-- OWNER: fill in GitHub handle(s) --> TBD | Approve each signing request by hand in SignPath before a release is signed. |

## Privacy

This program does not send any information to other networked systems unless the user asks for it,
with these exceptions:

- **Local AI models.** To offer a local assistant, it checks whether a model server is running on
  this computer: `localhost` ports 11434 and 1234 (common local model servers). These requests never leave
  the computer.
- **Update check.** It asks the GitHub API for the latest release of this repository to tell you
  when a new version exists. Only the usual request data (IP address, user agent) reaches GitHub;
  see the [GitHub privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).

Cloud AI providers and the ERP link are used only after the user sets them up and starts a request;
the data then goes to the provider or server the user chose, under that party's privacy policy.

## Report a problem

If a signed file behaves unexpectedly or you suspect misuse of the certificate, open an
[issue](https://github.com/datadrivenconstruction/OpenConstructionDesign/issues).
