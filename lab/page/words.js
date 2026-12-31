// Everything the page says, kept apart from the drawing so it can be tested on its own.
// The engine sends kinds, numbers and places; this file turns them into sentences.

export const DAY = 86_400_000;
export const YEAR = 365 * DAY;
export const WINTERS = 50;

/** The keepsakes, in the order of the engine's numbers 1 to 6. */
export const KEEPSAKES = [
  { n: 1, name: "the wedding photograph", short: "Wedding photo", icon: "photo", hue: "#e8b04a" },
  { n: 2, name: "the letters from the coast", short: "Letters", icon: "letter", hue: "#f0e2c0" },
  { n: 3, name: "The Tin Lanterns, live at the village hall", short: "Live tape", icon: "cassette", hue: "#e2553f" },
  { n: 4, name: "first steps, on video", short: "First steps", icon: "reel", hue: "#7fc4e8" },
  { n: 5, name: "grandfather's recipe book", short: "Recipes", icon: "book", hue: "#8fcf8a" },
  { n: 6, name: "the band's last rehearsal", short: "Last rehearsal", icon: "vinyl", hue: "#c39be0" },
];

/** The places, in the order of the engine's places 0 to 3. */
export const PLACES = [
  { name: "the Pictures folder", short: "Pictures", where: "on the family computer" },
  { name: "the Backup folder", short: "Backup", where: "on the same computer, same disk" },
  { name: "the small box", short: "Small box", where: "in the hall" },
  { name: "the drawer disk", short: "Drawer disk", where: "at Gran's flat, across town" },
];

export const HOUSES = ["the house", "Gran's flat"];

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTH_DAYS = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

export function keepsake(n) {
  return KEEPSAKES[n - 1]?.name ?? "a keepsake";
}

export function place(i) {
  return PLACES[i]?.name ?? "a place";
}

/** The calendar of the lab's own time: year 1 starts on 1 January, in winter. */
export function calendar(ms) {
  const year = Math.floor(ms / YEAR) + 1;
  let day = Math.floor((ms % YEAR) / DAY);
  let month = 0;
  while (month < 11 && day >= MONTH_DAYS[month]) {
    day -= MONTH_DAYS[month];
    month += 1;
  }
  const season = month === 11 || month < 2 ? "winter" : month < 5 ? "spring" : month < 8 ? "summer" : "autumn";
  // The winter of a year: December belongs to the next one.
  const winter = month === 11 ? year + 1 : year;
  return { year, month, day: day + 1, monthName: MONTHS[month], season, winter };
}

export function dateLine(ms) {
  const c = calendar(ms);
  return `${c.day} ${c.monthName}, year ${c.year}`;
}

/** A chance in parts per billion, as "1 in N" words a person can feel. */
export function chance(ppb) {
  if (ppb >= 1_000_000_000) return "certain";
  if (ppb <= 0) return "less than 1 in a billion";
  const odds = 1_000_000_000 / ppb;
  if (odds < 1.5) return "almost certain";
  return `1 in ${bigNumber(odds)}`;
}

export function bigNumber(x) {
  if (x >= 1e9) return `${trim(x / 1e9)} billion`;
  if (x >= 1e6) return `${trim(x / 1e6)} million`;
  if (x >= 1e4) return Math.round(x / 1000).toLocaleString("en") + ",000";
  return Math.round(x).toLocaleString("en");
}

function trim(x) {
  return x >= 10 ? Math.round(x).toString() : x.toFixed(1).replace(/\.0$/, "");
}

/** The chance of losing at least one of the kept keepsakes this year, in parts per billion. */
export function anyLoss(keepsakes) {
  let keep = 1;
  for (const k of keepsakes) if (k.accepted) keep *= 1 - Math.min(k.risk, 1e9) / 1e9;
  return Math.round((1 - keep) * 1e9);
}

/** How one keepsake stands, in a word and a line. */
export function standing(k, target) {
  if (!k.offered) return { word: "On the table", line: "Not given to the archive yet.", tone: "idle" };
  if (k.accepted && k.intact === 0) {
    return {
      word: "Lost",
      line: "Every copy was destroyed before the archive could copy it again.",
      tone: "lost",
    };
  }
  if (!k.receipt) return { word: "Not yet safe", line: "No receipt: the safe write is not finished.", tone: "wait" };
  if (k.counted >= target) return { word: "Kept", line: `${k.counted} of ${target} copies counted.`, tone: "kept" };
  return { word: "Receipt given", line: `${k.counted} of ${target} copies counted; repairing.`, tone: "short" };
}

const FATES = {
  "disk-died": (p) => (p <= 1 ? "The computer's disk died, and both folders on it." : `The disk of ${place(p)} died.`),
  flood: (p) => `Water came into ${HOUSES[p === 3 ? 1 : 0]}. Every place there is gone.`,
  "deleted-by-hand": (p, n) => `A tidy cousin deleted ${keepsake(n)} from ${place(p)} by hand. Nobody told the archive.`,
  "bit-flipped": (p, n) => `A bit flipped in ${keepsake(n)} on ${place(p)}. The file looks the same from outside.`,
  "bad-sector": (p, n) => `The sector under ${keepsake(n)} on ${place(p)} went bad.`,
  "power-cut": (p) => `The power failed at ${place(p)}. Whatever had not reached the disk is gone.`,
  "lies-on": (p) => `${cap(place(p))} now says "saved" after every write, and saves nothing until later.`,
  "lies-off": (p) => `${cap(place(p))} tells the truth about saving again.`,
  unplugged: (p) => `${cap(place(p))} was unplugged.`,
  plugged: (p) => `${cap(place(p))} is plugged back in.`,
  "old-image": (p) => `Someone restored last New Year's backup over ${place(p)}: old files, old journal.`,
  "engine-crash": () => "The engine stopped dead in the middle of its work.",
  "asked-removal": (p, n) => `You asked to remove ${keepsake(n)} from ${place(p)}, to free room there.`,
  "asked-check": (p) => `You asked the archive to check everything on ${place(p)} now.`,
  "count-folders": () => "From now on the archive counts copies by folder. It restarts under the new rule.",
  "count-disks": () => "From now on the archive counts copies by disk. It restarts under the new rule.",
  "count-houses": () => "From now on the archive counts copies by house. It restarts under the new rule.",
};

/** One note from the engine, as a sentence and a tone; null for notes the feed leaves out. */
export function sentence(note) {
  const k = keepsake(note.n);
  const p = place(note.place);
  switch (note.kind) {
    case "fate":
      return { tone: "fate", text: (FATES[note.name] ?? (() => "Fate struck."))(note.place, note.n) };
    case "receipt":
      return {
        tone: "receipt",
        text: `Receipt for ${k}: written, flushed, published, read back whole, and recorded in the journal.`,
      };
    case "stored":
      return { tone: "work", text: `${cap(k)} is now on ${p}.` };
    case "found-damaged":
      return { tone: "noticed", text: `Noticed: ${k} on ${p} has the wrong bytes.` };
    case "found-missing":
      return { tone: "noticed", text: `Noticed: ${k} is not on ${p} any more.` };
    case "set-aside":
      return { tone: "work", text: `Moved the damaged ${k} aside on ${p}. Kept, never deleted.` };
    case "approved":
      return { tone: "person", text: `Removal of ${k} from ${p} approved. It waits for proof.` };
    case "witnessed":
      return {
        tone: "proof",
        text: `${cap(place(note.from))} holds a freshly checked copy of ${k}: one witness for removing it from ${p}.`,
      };
    case "removed":
      return { tone: "proof", text: `Removed ${k} from ${p}, with its proof in the journal.` };
    case "writing":
      return note.from === undefined ? null : { tone: "work", text: `Copying ${k} from ${place(note.from)} to ${p}.` };
    case "opened":
      return { tone: "engine", text: "The engine opened and read every journal it could reach." };
    case "replayed":
      return { tone: "engine", text: "It rebuilt its index from the journals in the places' files." };
    case "fitted":
      return { tone: "engine", text: `A new, empty disk is in for ${p}. The archive checks it.` };
    case "not-accepted":
      return { tone: "wait", text: `${cap(k)} could not be accepted yet. It will be offered again.` };
    case "stopped":
      return { tone: "fate", text: "The engine stopped: two journals disagree. It waits for a person." };
    default:
      return null;
  }
}

/** A journal fact, short, for the till roll. */
export function factLine(fact) {
  const k = KEEPSAKES[fact.n - 1]?.short ?? "";
  const p = PLACES[fact.place]?.short ?? "";
  switch (fact.kind) {
    case "accepted":
      return `ACCEPTED   ${k}`;
    case "stored":
      return `STORED     ${k} @ ${p}`;
    case "checked":
      return `CHECKED    ${k} @ ${p} ok`;
    case "found-damaged":
      return `CHECKED    ${k} @ ${p} DAMAGED`;
    case "found-missing":
      return `CHECKED    ${k} @ ${p} MISSING`;
    case "set-aside":
      return `SET ASIDE  ${k} @ ${p}`;
    case "approved":
      return `APPROVED   remove ${k} @ ${p}`;
    case "witnessed":
      return `WITNESS    ${k} @ ${PLACES[fact.from]?.short ?? ""}`;
    case "removed":
      return `REMOVED    ${k} @ ${p}`;
    case "declared-place":
      return `PLACE      ${p}`;
    case "declared-domain":
      return "DOMAIN";
    default:
      return fact.kind.toUpperCase();
  }
}

/** Why the world refused a fate, in words. */
export function refusal(code) {
  return (
    {
      "no-file": "There is no such file there to touch.",
      "place-lost": "That place is gone already.",
      "no-image": "There is no backup image of that place yet.",
      already: "It is that way already.",
      refused: "The archive refused that request.",
      "not-lost": "That place is working; there is nothing to replace.",
    }[code] ?? "That did not happen."
  );
}

function cap(text) {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
