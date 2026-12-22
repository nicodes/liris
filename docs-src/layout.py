"""Shared HTML for a Pages project served from its own subdirectory."""

from html import escape

SITE = "https://nicodes.github.io/liris/"
REPO = "https://github.com/nicodes/liris"
NAV = (
    ("start", "Quickstart"),
    ("workspaces", "Workspaces"),
    ("guides", "Guides"),
    ("commands", "Commands"),
)


def link(href: str, text: str) -> str:
    return f'<a href="{escape(href)}">{escape(text)}</a>'


def heading(kicker: str, title: str, intro: str) -> str:
    lead = f'<p class="lede">{escape(intro)}</p>' if intro else ""
    return (
        '<header class="page-heading">'
        f'<p class="eyebrow">{escape(kicker)}</p><h1>{escape(title)}</h1>{lead}</header>'
    )


def aside(items: list[tuple[str, str]]) -> str:
    links = "\n".join(link(href, title) for href, title in items)
    return (
        '<aside class="on-page"><nav aria-label="On this page">'
        f'<strong class="eyebrow">On this page</strong>{links}</nav></aside>'
    )


def listing(text: str, label: str = "Terminal", language: str = "sh") -> str:
    icon = "terminal" if language in ("sh", "bash", "shell", "powershell") else "file"
    return (
        f'<figure class="listing"><figcaption class="listing-bar"><strong>'
        f'<span class="{icon}-icon" aria-hidden="true"></span>{escape(label)}</strong>'
        f'<button type="button" class="copy" aria-label="Copy {escape(label)} code" '
        'data-copy hidden></button></figcaption>'
        f'<pre tabindex="0"><code class="language-{escape(language)}">{escape(text, quote=False)}'
        '</code></pre></figure>'
    )


def page(path: str, title: str, description: str, body: str, image: str) -> str:
    section = path.split("/")[0]
    base = "../" * len(path.split("/")) if path else "./"
    canonical = SITE + (path + "/" if path else "")
    scripts = ["site"]
    if section == "commands" or path == "guides":
        scripts.append("filter")
    if not path or path == "start" or section == "workspaces":
        scripts.append("preview")
    javascript = "\n".join(f'<script src="{base}assets/{s}.js" defer></script>' for s in scripts)
    navigation = []
    for slug, name in NAV:
        current = ' aria-current="page"' if slug == section else ""
        navigation.append(f'<a href="{base}{slug}/"{current}>{name}</a>')
    full_title = escape(f"{title} · Liris") if path else "Liris · Creative tools for the command line and Studio"
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{full_title}</title>
<meta name="description" content="{escape(description)}">
<meta name="theme-color" content="#101419">
<link rel="canonical" href="{canonical}">
<meta property="og:title" content="{full_title}">
<meta property="og:description" content="{escape(description)}">
<meta property="og:image" content="{SITE}{image}">
<meta property="og:url" content="{canonical}">
<meta property="og:type" content="website">
<link rel="icon" href="{base}assets/liris.svg" type="image/svg+xml">
<link rel="stylesheet" href="{base}assets/site.css">
{javascript}
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<header class="masthead">
<div class="wrap masthead-inner">
<a class="brand" href="{base}"><img src="{base}assets/liris.svg" width="32" height="32" alt="">Liris</a>
<nav class="navigation" aria-label="Main">{''.join(navigation)}<a class="repo" href="{REPO}">GitHub <span aria-hidden="true">↗</span></a></nav>
</div>
</header>
<main id="main" class="wrap" tabindex="-1">
{body}
</main>
<footer class="wrap colophon">
<a href="{base}">Liris documentation</a>
<nav aria-label="Resources">{link(base + 'setup/', 'Setup and troubleshooting')}{link(REPO, 'GitHub')}{link(REPO + '/blob/main/README.md', 'README')}{link(base + 'assets/font-notices.txt', 'Fonts')}{link(base + 'assets/octicons-LICENSE.txt', 'Icons')}<a href="#main">Back to top ↑</a></nav>
</footer>
</body>
</html>""" + "\n"
