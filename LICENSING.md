# Licensing

Downrange is open source under the GNU Affero General Public License v3 (AGPL-3.0-only), with a
commercial licence for organisations that can't or don't want to meet the AGPL's terms. This
is the same model Yamcs, Grafana and Cal.com use.

| What | Where | Licence |
|---|---|---|
| The programs and libraries | `apps/`, `crates/`, `site/`, `scripts/`, everything not listed below | AGPL-3.0-only, in [LICENSE](LICENSE) |
| Examples, templates, sample missions and systems | `examples/`, `templates/`, `missions/`, `systems/` | MIT, in the `LICENSE` file in each folder |
| Enterprise modules | `ee/` | Commercial, in [ee/LICENSE](ee/LICENSE) |
| Third-party code Downrange is built from | `Cargo.lock` | Their own licences, listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) |

## What this means in practice

**Using Downrange costs nothing.** Run it for any purpose, commercial work and flight operations
included. Nothing you make with it is covered by the AGPL: mission files, layouts, workspaces,
recordings, reports and data are yours.

**Templates and examples are MIT** so that a workspace made from a template, or a sender
built from an example, carries no AGPL obligations.

**The file formats and protocols are open.** The mission file, layout file, workspace file,
system definition, frame format, stream protocol, plug-in protocol and recording layout are
documented in `docs/`. Anyone may implement them in any software under any licence.

**Changing Downrange and giving it to others** (as a download, inside a product, or as a service
people use over a network) means you share your changed source under the AGPL too.

**If that doesn't suit you**, buy a commercial licence. It lets you modify Downrange and ship it
inside a closed product, or run a modified version as a service, without publishing your
changes. See [COMMERCIAL.md](COMMERCIAL.md).

## Contributions

Contributors sign the [Contributor Licence Agreement](CLA.md) once. You keep the copyright in
your work. The agreement lets the project offer your contribution under the commercial licence
as well as the AGPL. Without it, dual licensing can't work. See [CONTRIBUTING.md](CONTRIBUTING.md).

## The name

The AGPL covers the code, not the name. Forks are welcome, under a different name. See
[TRADEMARKS.md](TRADEMARKS.md).

---

The licence texts are the legal terms. This page is a summary, not legal advice. `ee/LICENSE`,
`CLA.md` and `TRADEMARKS.md` are drafts that haven't been reviewed by a lawyer.
