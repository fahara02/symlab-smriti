# Fifty Winters, the Smriti lab

A page where the visitor plays fate against a family archive: six keepsakes, four places in two
homes, fifty years. It is the front page of <https://fahara02.github.io/symlab-smriti/>; the
documents sit behind it in `docs/`.

- `engine/` is the engine room, compiled to WebAssembly: the real `smriti-core`, the simulator's
  own places and index (`crates/smriti-core/tests/support`, included as they are), and a world that
  carries out the core's wishes and the visitor's faults. It is not a member of the workspace and
  is not published.
- `page/` is the page: plain JavaScript modules, no framework and no bundler.
- `test/` holds the page's word tests, a smoke test in headless Chromium, and `check.sh`, which runs
  everything on Linux.

```sh
sh lab/build-engine.sh        # lab/pkg: the engine and its JavaScript glue
node site/build.mjs           # site/_site: the lab, with the documents in docs/
sh lab/test/check.sh          # engine stories, lints, word tests, smoke test with screenshots
```
