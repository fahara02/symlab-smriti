// Builds the documentation site from the repository's Markdown, with no dependency but Node 18+.
//
//   node site/build.mjs          write site/_site (what GitHub Pages serves)
//
// Each page is one Markdown file rendered to plain HTML. Links between the rendered files point at
// their pages; every other relative link points at the file on GitHub.

import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";

import { escapeHtml, render } from "./markdown.mjs";

const REPOSITORY = "https://github.com/fahara02/symlab-smriti";
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outFolder = join(root, "site", "_site");

/** The pages, in the order of the navigation. A missing source file is skipped. */
const PAGES = [
  { source: "README.md", page: "index", label: "Overview" },
  { source: "DESIGN.md", page: "design", label: "Design" },
  { source: "docs/guarantees.md", page: "guarantees", label: "Guarantees" },
  { source: "docs/deliberate-breaks.md", page: "deliberate-breaks", label: "Deliberate breaks" },
  { source: "docs/requirements.md", page: "requirements", label: "Requirements" },
  { source: "docs/deviations.md", page: "deviations", label: "Deviations" },
  { source: "crates/smriti-store/README.md", page: "smriti-store", label: "smriti-store" },
  { source: "crates/smriti-layout/README.md", page: "smriti-layout", label: "smriti-layout" },
  { source: "crates/smriti-engine/README.md", page: "smriti-engine", label: "smriti-engine" },
  { source: "crates/smriti-sync/README.md", page: "smriti-sync", label: "smriti-sync" },
  { source: "crates/smriti-cli/README.md", page: "smriti-cli", label: "smriti-cli" },
  { source: "RESEARCH.md", page: "research", label: "Research" },
  { source: "CHANGELOG.md", page: "changelog", label: "Changelog" },
];

const NOTICE =
  "Symlab Smriti is free software under the MIT licence. It is not certified, and it makes no claim of " +
  "compliance with any standard.";

function main() {
  const pages = PAGES.filter((entry) => existsSync(join(root, entry.source)));
  const byPath = new Map(pages.map((entry) => [entry.source, entry.page]));
  rmSync(outFolder, { recursive: true, force: true });
  mkdirSync(outFolder, { recursive: true });
  for (const entry of pages) {
    const markdown = readFileSync(join(root, entry.source), "utf8");
    const href = (target) => linkTarget(target, entry.source, byPath);
    const { html, headings } = render(markdown, { href });
    const title = titleOf(markdown, entry.label);
    writeFileSync(join(outFolder, `${entry.page}.html`), frame({ entry, pages, title, html, headings }));
  }
  copyFileSync(join(root, "site", "style.css"), join(outFolder, "style.css"));
  writeFileSync(join(outFolder, ".nojekyll"), "");
  console.log(`site/_site: ${pages.length} pages (${pages.map((entry) => entry.page).join(", ")})`);
  return 0;
}

/** A link in `from` (a repository path), as it should stand on the page built from it. */
function linkTarget(href, from, byPath) {
  if (/^([a-z]+:|#)/i.test(href)) return href;
  const [path, fragment] = href.split("#");
  const anchor = fragment === undefined ? "" : `#${fragment}`;
  if (path === "") return anchor;
  const resolved = posix.normalize(posix.join(posix.dirname(from), path));
  const page = byPath.get(resolved);
  if (page !== undefined) return `${page}.html${anchor}`;
  const folder = resolved.endsWith("/") || (existsSync(join(root, resolved)) && statSync(join(root, resolved)).isDirectory());
  const kind = folder ? "tree" : "blob";
  return `${REPOSITORY}/${kind}/main/${resolved}${anchor}`;
}

/** The text of the first top heading, or the label. */
function titleOf(markdown, label) {
  const heading = /^#\s+(.+?)\s*$/m.exec(markdown);
  return heading ? heading[1].replace(/`/g, "") : label;
}

function navigation(current, pages) {
  const links = pages.map((entry) => {
    const here = entry.page === current ? ' aria-current="page"' : "";
    return `<a href="${entry.page}.html"${here}>${escapeHtml(entry.label)}</a>`;
  });
  links.push(`<a href="${REPOSITORY}">GitHub</a>`);
  return links.join("\n        ");
}

function contents(headings) {
  const second = headings.filter((heading) => heading.level === 2);
  if (second.length < 3) return "";
  const items = second.map((heading) => `<li><a href="#${heading.id}">${heading.html}</a></li>`);
  return `<nav class="contents" aria-label="On this page">
        <p>On this page</p>
        <ol>
          ${items.join("\n          ")}
        </ol>
      </nav>`;
}

function frame({ entry, pages, title, html, headings }) {
  return `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>${escapeHtml(title)} · Symlab Smriti</title>
    <meta name="description" content="Symlab Smriti, an archive engine: ${escapeHtml(title)}." />
    <link rel="stylesheet" href="style.css" />
  </head>
  <body>
    <a class="skip" href="#main">Skip to the text</a>
    <header class="top">
      <a class="brand" href="index.html">Symlab Smriti</a>
      <nav class="pages" aria-label="Documents">
        ${navigation(entry.page, pages)}
      </nav>
    </header>
    <div class="layout">
      ${contents(headings)}
      <main id="main">
        <article>
${html}
        </article>
        <p class="source"><a href="${REPOSITORY}/blob/main/${entry.source}">Read ${escapeHtml(entry.source)} on GitHub</a></p>
      </main>
    </div>
    <footer>
      <p>${NOTICE}</p>
      <p>Built from the repository's Markdown by <code>node site/build.mjs</code>.</p>
    </footer>
  </body>
</html>
`;
}

process.exitCode = main();
