#!/usr/bin/env python3
"""Build the Downrange website into site-out/.

    pip install markdown-it-py mdit-py-plugins
    scripts/build-site.sh                  # optional: the browser version, served at /try/
    python3 scripts/build-website.py
    python3 -m http.server -d site-out 8080

Pages come from website/pages/*.html, wrapped in website/templates/page.html. Documentation
comes from the Markdown files listed in DOCS below, so the docs on the site and in the
repository are the same files. Links between them are rewritten to site addresses; links to
anything else in the repository go to GitHub. All addresses are relative, so the site works
under any path, which is how GitHub Pages serves a project (/downrange/).
"""

import html
import json
import os
import posixpath
import re
import shutil
import sys
import urllib.request
from pathlib import Path

from markdown_it import MarkdownIt
from mdit_py_plugins.anchors import anchors_plugin

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "site-out"
# Where the code and the site live. A fork, or the site on its own domain, sets these.
OWNER_REPO = os.environ.get("DOWNRANGE_REPO", "joeyheo/downrange")
REPO = f"https://github.com/{OWNER_REPO}"
SITE = os.environ.get("DOWNRANGE_SITE", f"https://{OWNER_REPO.split('/')[0]}.github.io/{OWNER_REPO.split('/')[1]}/")
SITE_PATH = "/" + SITE.split("://", 1)[-1].split("/", 1)[-1].strip("/") + "/" if SITE.split("://", 1)[-1].count("/") > 1 else "/"

# (group, slug, source, sidebar label). Order is the sidebar order.
DOCS = [
    ("Start here", "evaluation-guide", "docs/08-evaluation-guide.md", "Evaluation guide"),
    ("Start here", "first-run", "docs/16-first-run.md", "Starting from a file you have"),
    ("Start here", "workspaces", "docs/18-workspaces.md", "Workspaces and the start screen"),
    ("Start here", "web-version", "docs/17-web-version.md", "The web version"),
    ("Build your console", "mission-file", "docs/11-mission-file.md", "The mission file"),
    ("Build your console", "dashboards", "docs/12-dashboards.md", "Dashboards"),
    ("Build your console", "operations-time", "docs/20-operations-time.md", "T-0, sequences and clocks"),
    ("Build your console", "system-definition", "docs/14-system-definition.md", "The system definition"),
    ("Build your console", "model-based-monitoring", "docs/15-model-based-monitoring.md", "Model-based monitoring"),
    ("Build your console", "plugins", "docs/13-plugins.md", "Analysis plug-ins"),
    ("Build your console", "versioning", "docs/09-versioning.md", "Versions and compatibility"),
    ("How it's built", "architecture", "docs/02-architecture.md", "Architecture"),
    ("How it's built", "intelligence", "docs/03-intelligence-spec.md", "Measured, estimated, predicted"),
    ("How it's built", "ux-spec", "docs/04-ux-spec.md", "UX specification"),
    ("How it's built", "benchmarks", "docs/05-benchmarks.md", "Benchmarks"),
    ("How it's built", "fuzzing", "docs/10-fuzzing.md", "Fuzzing and dependency checks"),
    ("How it's built", "decisions", "docs/adr/README.md", "Decision records"),
    ("Research", "research", "docs/07-research.md", "Research direction"),
    ("Research", "operator-displays", "docs/research/operator-displays.md", "What operators need on screen"),
    ("Research", "other-systems", "docs/research/competitive-architecture.md", "How other systems are built"),
    ("Research", "standards", "docs/research/standards.md", "Standards"),
    ("The project", "release-notes", "RELEASE_NOTES.md", "Release notes"),
    ("The project", "changelog", "CHANGELOG.md", "Changelog"),
    ("The project", "roadmap", "docs/06-roadmap.md", "Roadmap"),
    ("The project", "licensing", "LICENSING.md", "Licensing"),
    ("The project", "business-model", "docs/19-licensing.md", "The business model"),
    ("The project", "commercial", "COMMERCIAL.md", "Commercial licence"),
    ("The project", "trademarks", "TRADEMARKS.md", "The name"),
    ("The project", "contributing", "CONTRIBUTING.md", "Contributing"),
    ("The project", "cla", "CLA.md", "Contributor agreement"),
    ("The project", "security", "SECURITY.md", "Security"),
]
# Decision records get pages too, listed under "Decision records" rather than in the sidebar.
for adr in sorted((ROOT / "docs/adr").glob("[0-9][0-9][0-9]-*.md")):
    DOCS.append(("Decision records", "adr-" + adr.stem, f"docs/adr/{adr.name}", None))

SLUG = {src: slug for _, slug, src, _ in DOCS}


def version():
    text = (ROOT / "Cargo.toml").read_text()
    return re.search(r'^version = "([^"]+)"', text, re.M).group(1)


def release_info(tag):
    """Sizes and date of the published release, if GitHub answers. The site builds without."""
    try:
        req = urllib.request.Request(
            f"https://api.github.com/repos/{OWNER_REPO}/releases/tags/{tag}",
            headers={"Accept": "application/vnd.github+json", "User-Agent": "downrange-website"},
        )
        if os.environ.get("GH_TOKEN"):  # in the workflow, so shared runners don't hit the anonymous limit
            req.add_header("Authorization", "Bearer " + os.environ["GH_TOKEN"])
        with urllib.request.urlopen(req, timeout=10) as r:
            data = json.load(r)
        return {
            "date": data.get("published_at", "")[:10],
            "sizes": {a["name"]: a["size"] for a in data.get("assets", [])},
        }
    except Exception as e:  # offline builds are fine
        print(f"note: no release info for {tag} ({e.__class__.__name__}); building without sizes", file=sys.stderr)
        return {"date": "", "sizes": {}}


def fill(text, values):
    def sub(m):
        key = m.group(1)
        if key not in values:
            raise KeyError(f"no value for {{{{{key}}}}}")
        return values[key]

    return re.sub(r"\{\{(\w+)\}\}", sub, text)


def meta(text, key, default=""):
    m = re.search(r"<!--\s*" + key + r":\s*(.*?)\s*-->", text)
    return m.group(1) if m else default


def mdit():
    md = MarkdownIt("commonmark", {"html": True, "linkify": False, "typographer": False}).enable(["table", "strikethrough"])
    md.use(anchors_plugin, min_level=2, max_level=3, permalink=True, permalinkSymbol="#", permalinkBefore=False)
    return md


def rewrite_links(body, src, root):
    """Make every relative link in a rendered doc point somewhere that exists on the site."""
    src_dir = posixpath.dirname(src)

    def target(url):
        if re.match(r"^(https?:|mailto:|#|data:)", url):
            return url
        path, _, anchor = url.partition("#")
        anchor = "#" + anchor if anchor else ""
        full = posixpath.normpath(posixpath.join(src_dir, path)) if path else src
        if full in SLUG:
            return f"{root}docs/{SLUG[full]}/{anchor}"
        if full.startswith("docs/img/"):
            return f"{root}img/{posixpath.basename(full)}"
        if full == "README.md":
            return f"{REPO}#readme"
        kind = "tree" if (ROOT / full).is_dir() else "blob"
        return f"{REPO}/{kind}/main/{full}{anchor}"

    def attr(m):
        return f'{m.group(1)}="{html.escape(target(html.unescape(m.group(2))), quote=True)}"'

    return re.sub(r'\b(href|src)="([^"]*)"', attr, body)


def sidebar(current, root):
    out, group = [], None
    for g, slug, _, label in DOCS:
        if label is None:
            continue
        if g != group:
            if group is not None:
                out.append("</ul>")
            out.append(f"<h4>{html.escape(g)}</h4><ul>")
            group = g
        cur = ' aria-current="page"' if slug == current else ""
        out.append(f'<li><a href="{root}docs/{slug}/"{cur}>{html.escape(label)}</a></li>')
    out.append("</ul>")
    # A <details> so that on a phone the list folds away above the page; open on wide screens.
    return ('<nav class="sidebar" aria-label="Documentation"><details class="docnav" open>'
            '<summary>Documentation pages</summary>' + "\n".join(out) + "</details></nav>")


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def main():
    ver = version()
    tag = f"v{ver}"
    info = release_info(tag)
    dl = f"{REPO}/releases/download/{tag}/"
    files = {
        "windows": f"downrange-{tag}-windows-x86_64.zip",
        "macos": f"downrange-{tag}-macos-arm64.zip",
        "linux": f"downrange-{tag}-linux-x86_64.tar.gz",
    }

    def size(name):
        n = info["sizes"].get(name)
        return f", {n / 1e6:.0f} MB" if n else ""

    common = {
        "version": ver,
        "repo": REPO,
        "issues": f"{REPO}/issues/new/choose",
        "releases": f"{REPO}/releases",
        "release_url": f"{REPO}/releases/tag/{tag}",
        "released": f", released {info['date']}" if info["date"] else "",
        "site": SITE,
    }
    for os_name, f in files.items():
        common[f"dl_{os_name}"] = dl + f
        common[f"file_{os_name}"] = f
        common[f"size_{os_name}"] = size(f)

    template = (ROOT / "website/templates/page.html").read_text()
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir()

    def page(rel_dir, title, description, body, current="", raw=False, root=None, name="index.html"):
        """raw: the body is rendered Markdown, whose own {{...}} text must stay as it is."""
        if root is None:
            root = "../" * (0 if rel_dir == "" else rel_dir.strip("/").count("/") + 1)
        values = dict(common, root=root, title=html.escape(title), description=html.escape(description))
        for k in ("use", "docs", "download"):
            values[f"cur_{k}"] = ' aria-current="page"' if current == k else ""
        values["body"] = "{{body}}"
        out = fill(template, values)
        out = out.replace("{{body}}", body if raw else fill(body, values), 1)
        write(OUT / rel_dir / name, out)

    # Hand-written pages.
    for src in sorted((ROOT / "website/pages").glob("*.html")):
        text = src.read_text()
        rel = "" if src.stem == "index" else f"{src.stem}/"
        body = re.sub(r"<!--.*?-->\n?", "", text, flags=re.S)
        if meta(text, "layout") == "docs":
            body = f'<div class="wrap docs">{sidebar("", "../")}<article>{body}</article></div>'
        page(rel, meta(text, "title", "Downrange"), meta(text, "description"), body, meta(text, "current"))

    # Documentation.
    md = mdit()
    for group, slug, src, label in DOCS:
        text = (ROOT / src).read_text()
        h1 = re.search(r"^# (.+)$", text, re.M)
        title = h1.group(1).strip() if h1 else (label or slug)
        root = "../../"
        body = rewrite_links(md.render(text), src, root)
        current = slug if label else "decisions"
        edit = f"{REPO}/edit/main/{src}"
        article = (
            f'<article class="prose">{body}'
            f'<div class="docmeta"><a href="{edit}">Edit this page on GitHub</a>'
            f'<a href="{REPO}/blob/main/{src}">View the source file</a>'
            f'<a href="{common["issues"]}">Report a problem</a></div></article>'
        )
        page(f"docs/{slug}/", f"{title}: Downrange", f"Downrange documentation: {title}", f'<div class="wrap docs">{sidebar(current, root)}{article}</div>', "docs", raw=True)

    # Assets, screenshots, and the browser version.
    shutil.copytree(ROOT / "website/assets", OUT / "assets")
    shutil.copytree(ROOT / "docs/img", OUT / "img")
    dist = ROOT / "site-dist"
    if (dist / "index.html").exists():
        shutil.copytree(dist, OUT / "try")
    else:
        print("note: site-dist/ not built; /try/ gets a pointer instead. Run scripts/build-site.sh first.", file=sys.stderr)
        page("try/", "Try Downrange in your browser", "", '<div class="wrap page-head"><h1>Try it in your browser</h1><p>This build of the site was made without the browser version. Run <code>scripts/build-site.sh</code> before building the site.</p></div>')
    (OUT / ".nojekyll").touch()
    # GitHub Pages serves this for any missing address, at that address, so its links are absolute.
    page("", "Page not found: Downrange", "", '<div class="wrap page-head"><h1>That page isn\'t here</h1><p>It may have moved when the docs were reorganised. Try the <a href="{{root}}docs/">documentation</a> or the <a href="{{root}}">home page</a>.</p></div>', root=SITE_PATH.replace("//", "/"), name="404.html")

    count = sum(1 for _ in OUT.rglob("index.html"))
    print(f"built {count} pages into {OUT.relative_to(ROOT)}/")


if __name__ == "__main__":
    main()
