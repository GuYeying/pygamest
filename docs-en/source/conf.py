import os
import sys
sys.path.insert(0, os.path.abspath('../../'))


def _cargo_version():
    """Read the version from [package] in Cargo.toml so docs never drift from the crate."""
    root = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
    in_pkg = False
    try:
        with open(os.path.join(root, 'Cargo.toml'), encoding='utf-8') as f:
            for raw in f:
                line = raw.strip()
                if line.startswith('['):
                    in_pkg = line == '[package]'
                    continue
                if in_pkg and line.startswith('version'):
                    return line.split('=', 1)[1].strip().strip('"\'')
    except OSError:
        pass
    return '0.0.0'


project = 'pygamest'
copyright = '2026, GuYeying'
author = 'GuYeying'
language = "en"
release = _cargo_version()
version = '.'.join(release.split('.')[:2])

extensions = [
    "myst_parser",
    "sphinx_rtd_theme",
    "sphinx.ext.autodoc",
    "sphinx_autodoc_typehints",
    "sphinx.ext.viewcode",
    "sphinx_design",  # ✅ 新增：卡片、图标网格组件，就是Arcade首页的核心
]

source_suffix = {
    '.rst': 'restructuredtext',
    '.md': 'markdown',
}
root_doc = 'index'

html_theme = "sphinx_rtd_theme"
html_theme_options = {
    "navigation_depth": 4,
    "collapse_navigation": False,
    "sticky_navigation": True,
}

html_static_path = ['_static']

html_context = {
    "display_github": True,
    "github_user": "GuYeying",
    "github_repo": "pygamest",
    "github_version": "main",
    "conf_py_path": "/docs-en/source/",
}

# ✅ 开启myst支持sphinx-design的网格、卡片语法
myst_enable_extensions = [
    "colon_fence",
    "deflist",
    "attrs_block",
]
