# The website

Source for https://joeyheo.github.io/downrange/. The `pages` workflow builds and publishes it when
something it's made from changes on `main`.

| Path | What it is |
|---|---|
| `templates/page.html` | The frame every page shares: the pre-release band, the header, the footer |
| `pages/*.html` | The hand-written pages: home, download, use cases, the docs index |
| `assets/` | CSS, a little JavaScript, the mark, and the fonts (B612 and Atkinson Hyperlegible, both SIL OFL, licences beside them) |
| `../docs/*.md` and the top-level `*.md` | The documentation. `scripts/build-website.py` lists which files become pages and in what order |
| `../docs/img/` | Screenshots, used by the site and the README |

To build and look at it locally:

```sh
pip install -r website/requirements.txt
scripts/build-site.sh                # optional: the browser version at /try/
python3 scripts/build-website.py     # writes site-out/
python3 -m http.server -d site-out 8080
```

`{{name}}` in a page is filled in by the build: `root` (the relative path back to the top),
`version`, the download links, and a few others listed in `main()` of the build script. A page
starts with `<!-- title: ... -->` and `<!-- description: ... -->` comments; `<!-- current: ... -->`
underlines its item in the header, and `<!-- layout: docs -->` gives it the docs sidebar.

The screenshots come from real runs of each template on a virtual display. Retake them after a
visible change, or they'll show an older console.
