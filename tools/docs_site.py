"""Keep repo-relative paths in the site without copying raw benchmark data."""

from pathlib import Path
import subprocess
from urllib.parse import quote, unquote, urlsplit, urlunsplit

from markdown.extensions import Extension
from markdown.treeprocessors import Treeprocessor
from mkdocs.structure.files import File, Files

ROOT = Path(__file__).resolve().parents[1]


def on_config(config):
    config.markdown_extensions.append(RepositoryLinks(config.repo_url))
    return config


def repo_links(config):
    return next(ext for ext in config.markdown_extensions if isinstance(ext, RepositoryLinks))


def on_files(files, config):
    # Keep docs/ and specs/ in the site paths so links also work on GitHub.
    sources = [ROOT / "README.md"]
    for folder in ("docs", "specs"):
        sources.extend(sorted((ROOT / folder).rglob("*.md")))
    sources.extend(path for path in sorted((ROOT / "docs/assets").rglob("*")) if path.is_file())
    # MkDocs attaches theme assets before calling on_files. Keep them while
    # dropping the default docs_dir view (which strips the docs/ prefix).
    theme_files = [file for file in files if Path(file.src_dir).resolve() != ROOT / "docs"]
    pages = [
        File(path.relative_to(ROOT).as_posix(), str(ROOT), config.site_dir, config.use_directory_urls)
        for path in sources
    ]
    files = Files([*theme_files, *pages])
    repo_links(config).rendered = {file.src_uri for file in files}
    return files


def on_page_markdown(markdown, *, page, config, **kwargs):
    repo_links(config).source = ROOT / page.file.src_uri
    return markdown


class RepositoryLinks(Extension):
    """Link non-rendered, tracked repo files to GitHub at the checked-out revision."""

    def __init__(self, repo_url):
        super().__init__()
        self.repo_url = urlsplit(repo_url.rstrip("/"))
        self.revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True
        ).strip()
        tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT, text=True)
        self.tracked = set(tracked.rstrip("\0").split("\0"))
        self.directories = {
            directory.as_posix()
            for file in self.tracked
            for directory in Path(file).parents
        }
        self.source = ROOT
        self.rendered = set()

    def extendMarkdown(self, md):
        # After inline parsing, before MkDocs rewrites links between pages.
        md.treeprocessors.register(ResolveRepositoryLinks(md, self), "vvf_repo_links", 2)


class ResolveRepositoryLinks(Treeprocessor):
    def __init__(self, md, extension):
        super().__init__(md)
        self.extension = extension

    def run(self, root):
        for element in root.iter("a"):
            href = element.get("href")
            if not href:
                continue
            parts = urlsplit(href)
            if parts.scheme or parts.netloc or not parts.path:
                continue
            path = (self.extension.source.parent / unquote(parts.path)).resolve()
            if not path.is_relative_to(ROOT):
                continue
            relative = path.relative_to(ROOT).as_posix()
            if relative in self.extension.rendered:
                continue
            if relative in self.extension.tracked and path.is_file():
                kind = "blob"
            elif relative in self.extension.directories and path.is_dir():
                kind = "tree"
            else:
                continue  # Let MkDocs warn about unresolved links.
            repo = self.extension.repo_url
            repo_path = f"{repo.path}/{kind}/{self.extension.revision}/{quote(relative)}"
            element.set(
                "href",
                urlunsplit(repo._replace(path=repo_path, query=parts.query, fragment=parts.fragment)),
            )
