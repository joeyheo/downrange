# Licensing and the business model

Status: decided by Joey on 2026-11-25, replacing the closed-source model from earlier the same
day. **Not legal advice. `ee/LICENSE`, `CLA.md` and `TRADEMARKS.md` are drafts no lawyer has
read.**

## The model

Open core with dual licensing. The summary for users is in [LICENSING.md](../LICENSING.md).

| Part | Licence | Why |
|---|---|---|
| Programs and libraries | AGPL-3.0-only | Open source by any definition. A company that ships or hosts a modified closed version must buy a licence instead |
| Templates, examples, sample missions | MIT | A workspace made from a template, or a sender built from an example, owes nothing |
| File formats and protocols | Free to implement | Adoption. Other tools reading Downrange files is good for Downrange |
| `ee/` | Commercial | Paid features for organisations. Empty today |
| The name | Trademark policy | Forks must rename |

## Projects this copies, and what each one teaches

These were looked up on 2026-11-25. Each line says where the claim comes from.

**Yamcs** is the closest match: open-source mission control from Space Applications Services,
used with ESA. It's AGPL with a commercial licence. The commercial licence removes the
obligation to disclose proprietary code, and adds professional support and enterprise
modules (yamcs.org/enterprise). Community support runs on GitHub; enterprise support can use
private trackers (yamcs.org/about). Downrange follows this most closely.

**Grafana** moved its core from Apache-2.0 to AGPL in 2021, kept plugins, agents and some
libraries under Apache, sells Grafana Enterprise and Grafana Cloud under a commercial
licence, and uses a CLA so it can relicense contributions (grafana.com blog, April 2021).
Downrange takes the split: AGPL core, permissive edges.

**GitLab** is the source of the `ee/` folder. Enterprise code lives in a top-level `ee/`
directory under its own licence; deleting that folder leaves the free edition, and the free
edition must work without it (docs.gitlab.com, EE feature guidelines). Its core is MIT.

**Cal.com** moved from MIT to AGPL and put enterprise features (SSO, SAML, SCIM) in `/ee`
under a commercial licence (cal.com blog). It later moved its production code private and
kept a reduced open version, Cal.diy (cal.com blog). That's a warning about keeping two
editions in step.

**Foxglove** is the warning closest to home: a robotics visualiser that started open core
under MPL-2.0, then discontinued the open-source edition in 2024 because it couldn't fund
full-time development while releasing most of its code (foxglove.dev blog). BMW and others
forked the last open version as Lichtblick. Lesson: decide early what is paid, so the open
version never has to be taken away.

**Rerun** is the permissive alternative: MIT and Apache-2.0, with a separate commercial hosted
product (rerun.io). Most adoption, least protection. Considered and not chosen.

## How money comes in

In the order they become realistic:

1. **Support and integration.** Teams pay for help connecting their vehicle, ground station
   or test stand. This works from the first customer and needs no extra code.
2. **Commercial licences.** For companies that embed Downrange in a product or whose legal team
   won't accept the AGPL.
3. **Enterprise modules in `ee/`.** Built once paying users ask for them. Candidates are
   listed in `ee/README.md`.
4. **Hosted or managed service.** Only if teams ask for it. Downrange's offline-first design
   stays the default.

## What the AGPL does and doesn't do here

- It doesn't stop copying. Anyone can fork. The protection is that a closed fork is a licence
  violation, and an open fork has to share its changes, which Downrange can take back.
- Downrange is mostly a desktop program. The AGPL's network clause matters for the browser
  console and any hosted version. For desktop use it behaves like the GPL.
- Using Downrange internally, unmodified or modified, never triggers anything.
- Some companies ban AGPL software outright. That's the market for the commercial licence.

## The CLA

Dual licensing only works if the project holds the rights to offer all of the code
commercially. So every contributor signs `CLA.md` once. Grafana does the same.

To collect signatures without paid CI, install **CLA Assistant** (cla-assistant.io), a free
GitHub app, on the public repository and point it at `CLA.md`. It comments on each pull
request and records who signed. This needs no GitHub Actions minutes.

Before the first outside pull request is merged, the CLA should be read by a lawyer.

## The name

"Downrange" is not registered, and no trademark search has been done for it. The project was
called VECTRA until November 2026 and was renamed because Vectra AI, a network-security
company, already uses that name for software. "Downrange" is an ordinary word in rocketry and
shooting, so other products may use it too. Before spending money on a brand or forming a
company around it, check the USPTO and KIPO trademark databases for software classes (9 and
42) and get advice. Renaming early is cheap; renaming after launch isn't.

## Going public: checklist

- [ ] Read the git history for anything that shouldn't be public (`scripts/history-scan.sh`)
- [ ] Make the repository public in GitHub settings
- [ ] Install CLA Assistant and point it at `CLA.md`
- [ ] Turn on Issues and Discussions for feedback
- [ ] Have a lawyer read `ee/LICENSE`, `CLA.md`, `TRADEMARKS.md`
- [ ] Trademark search on the name
