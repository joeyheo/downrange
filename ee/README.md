# Enterprise modules

This folder is for features that are sold, under [ee/LICENSE](LICENSE). It's empty for now.
Everything Downrange does today is outside this folder and is AGPL.

The rule for what goes here, borrowed from GitLab and Cal.com: features a single engineer or a
small team needs stay open. Features that only matter once an organisation runs Downrange across
many people, sites or programmes can go here.

Likely candidates, none built yet:

- Sign-in through the organisation's identity provider (SAML, OIDC) and per-role permissions
- Several consoles sharing one session across sites, with an audit trail of who did what
- A managed update channel with signed releases and staged roll-out
- Long-term storage and search across many recordings
- Export packs for specific test and certification paperwork

The build works the same with this folder deleted. That's a rule: open-source Downrange must
never depend on anything here.
