// The page's words: the calendar, the odds, the standing of a keepsake, and a sentence for every
// note the engine can send.
import assert from "node:assert/strict";
import { test } from "node:test";

import { DAY, YEAR, anyLoss, calendar, chance, factLine, refusal, sentence, standing } from "../page/words.js";

test("the calendar starts on 1 January of year 1, in winter", () => {
  assert.deepEqual(calendar(0), { year: 1, month: 0, day: 1, monthName: "January", season: "winter", winter: 1 });
  const lastDay = calendar(YEAR - 1);
  assert.equal(lastDay.monthName, "December");
  assert.equal(lastDay.day, 31);
  assert.equal(lastDay.winter, 2, "December belongs to the next winter");
  assert.equal(calendar(YEAR).year, 2);
  assert.equal(calendar(100 * DAY).season, "spring");
  assert.equal(calendar(200 * DAY).season, "summer");
  assert.equal(calendar(300 * DAY).season, "autumn");
});

test("odds read as one in so many", () => {
  assert.equal(chance(1_000_000_000), "certain");
  assert.equal(chance(1_000), "1 in 1 million");
  assert.equal(chance(400), "1 in 2.5 million");
  assert.equal(chance(50_000), "1 in 20,000");
  assert.equal(chance(0), "less than 1 in a billion");
});

test("the chance of losing anything combines every kept keepsake", () => {
  const one = { accepted: true, risk: 100_000_000 };
  assert.equal(anyLoss([one]), 100_000_000);
  assert.equal(anyLoss([one, one]), 190_000_000);
  assert.equal(anyLoss([{ accepted: false, risk: 1e9 }]), 0);
});

test("a keepsake is called kept only at its target, and safe only with a receipt", () => {
  const base = { offered: true, accepted: true, receipt: true, counted: 3, intact: 3 };
  assert.equal(standing({ offered: false }, 3).word, "On the table");
  assert.equal(standing({ ...base, receipt: false, accepted: false, counted: 0 }, 3).word, "Not yet safe");
  assert.equal(standing({ ...base, counted: 2 }, 3).word, "Receipt given");
  assert.equal(standing(base, 3).word, "Kept");
  assert.equal(standing({ ...base, intact: 0 }, 3).word, "Lost");
});

test("every fate the engine names has its own sentence", () => {
  const names = [
    "disk-died", "flood", "deleted-by-hand", "bit-flipped", "bad-sector", "power-cut", "lies-on", "lies-off",
    "unplugged", "plugged", "old-image", "engine-crash", "asked-removal", "asked-check", "count-folders",
    "count-disks", "count-houses",
  ];
  for (const name of names) {
    const said = sentence({ kind: "fate", name, n: 1, place: 2 });
    assert.notEqual(said.text, "Fate struck.", name);
    assert.doesNotMatch(said.text, /undefined/, name);
  }
});

test("notes become sentences, and routine work stays out of the feed", () => {
  assert.match(sentence({ kind: "receipt", n: 3, place: 0 }).text, /^Receipt for The Tin Lanterns/);
  assert.match(sentence({ kind: "found-missing", n: 1, place: 2 }).text, /^Noticed: the wedding photograph is not on the small box/);
  assert.match(sentence({ kind: "witnessed", n: 1, place: 2, from: 3 }).text, /^The drawer disk holds/);
  assert.equal(sentence({ kind: "checking", n: 1, place: 0 }), null);
  assert.equal(sentence({ kind: "writing", n: 1, place: 0 }), null, "a first write is drawn, not told");
  assert.match(sentence({ kind: "writing", n: 1, place: 3, from: 2 }).text, /^Copying/);
});

test("journal facts fit the till roll, and refusals are explained", () => {
  assert.equal(factLine({ kind: "stored", n: 1, place: 3 }), "STORED     Wedding photo @ Drawer disk");
  assert.equal(factLine({ kind: "found-damaged", n: 2, place: 2 }), "CHECKED    Letters @ Small box DAMAGED");
  assert.equal(refusal("no-file"), "There is no such file there to touch.");
  assert.equal(refusal("something-new"), "That did not happen.");
});
