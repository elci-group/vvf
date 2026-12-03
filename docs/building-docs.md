# Building the documentation

The HTML site uses the repository's existing Markdown as its source. Edit the Markdown in `docs/` and `specs/`, or the root `README.md` for the homepage. The rendered site keeps links between those files and links to GitHub for supporting files that are not rendered.

From the repository root, use Python 3.11 or later:

```sh
python -m venv .venv
. .venv/bin/activate
python -m pip install -r tools/docs-requirements.txt
python -m mkdocs build --strict
```

Open `site/index.html` to browse the HTML, or serve it for search and live editing:

```sh
python -m mkdocs serve
```

The [Docs workflow](https://github.com/elci-group/vvf/actions/workflows/docs.yml) checks the build and uploads an HTML artifact. It does not deploy a public site. If you download the artifact, extract it, open a shell in the extracted directory and run `python -m http.server 8000` for full search support.

Repository files that are not included in the HTML build, such as large raw measurement logs and source code, link to the revision being built. The build does not fetch externally hosted content or require a Rust toolchain.
