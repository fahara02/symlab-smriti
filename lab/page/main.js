// Fifty Winters: the page around the real engine. The engine (smriti-core in WebAssembly, with
// the simulator's places) decides; this file deals the visitor's fates, lets time pass, and
// draws what the engine reports.

import init, { Lab } from "./pkg/smriti_lab.js";
import { ICONS, buildScene } from "./scene.js";
import { play, setSound } from "./sound.js";
import {
  DAY,
  KEEPSAKES,
  PLACES,
  WINTERS,
  YEAR,
  anyLoss,
  calendar,
  chance,
  dateLine,
  factLine,
  keepsake,
  refusal,
  sentence,
  standing,
} from "./words.js";

const $ = (id) => document.getElementById(id);

/** Fate's hand. `target` says what the card is played on. */
const CARDS = [
  { id: "cousin", fate: "delete", title: "A tidy cousin", line: "Deletes one copy by hand.", target: "copy", glyph: "✂" },
  { id: "ray", fate: "flip", title: "A cosmic ray", line: "Flips one bit in one copy.", target: "copy", glyph: "✦" },
  { id: "sector", fate: "sector", title: "A bad sector", line: "One copy can no longer be read.", target: "copy", glyph: "▦" },
  { id: "disk", fate: "kill", title: "The disk dies", line: "And every folder on it.", target: "place", glyph: "✕" },
  { id: "flood", fate: "flood", title: "Flood", line: "Every place in one home.", target: "place", glyph: "≈" },
  { id: "power", fate: "power", title: "Power cut", line: "Unsaved writes vanish.", target: "place", glyph: "ϟ" },
  { id: "restore", fate: "restore", title: "An old backup", line: "Last New Year's, restored over a place.", target: "place", glyph: "↺" },
  { id: "liar", fate: "lie", title: "A lying disk", line: "Says “saved”. Isn't. Play again to cure.", target: "place", glyph: "¿" },
  { id: "plug", fate: "unplug", title: "Unplug", line: "Or plug back in.", target: "place", glyph: "⏚" },
  { id: "crash", fate: "crash", title: "Engine crash", line: "Stops dead mid-step.", target: "none", glyph: "■" },
  { id: "remove", fate: "remove", title: "Free up room", line: "You approve removing a copy.", target: "copy", glyph: "−", keeper: true },
  { id: "check", fate: "check", title: "Check now", line: "Ask for every copy on a place.", target: "place", glyph: "◎", keeper: true },
];

const state = {
  lab: null,
  report: null,
  playing: false,
  daysPerSecond: 30,
  armed: null,
  noticed: 0,
  faults: 0,
  feed: [],
  routine: 0,
  recipe: new Map(),
  steps: new Set(),
  pendingNotice: false,
  talliedAt: 0,
  last: 0,
};

let scene = null;

async function start() {
  $("noscript").hidden = true;
  await init();
  state.lab = new Lab(Math.floor(Math.random() * 1e9));
  scene = buildScene($("scene"), KEEPSAKES);
  buildCards();
  buildKeepsakes();
  wire();
  pull();
  document.body.dataset.ready = "true";
  requestAnimationFrame(frame);
}

function buildCards() {
  $("cards").innerHTML = CARDS.map(
    (card) => `<button type="button" class="card${card.keeper ? " keeper" : ""}" data-card="${card.id}" aria-pressed="false">
      <span class="glyph" aria-hidden="true">${card.glyph}</span>
      <span class="card-title">${card.title}</span>
      <span class="card-line">${card.line}</span>
    </button>`,
  ).join("");
}

function iconSvg(k) {
  return `<svg viewBox="0 0 24 24" aria-hidden="true" style="--k:${k.hue}">${ICONS[k.icon]}</svg>`;
}

function buildKeepsakes() {
  $("keepsakes").innerHTML = KEEPSAKES.map(
    (k) => `<li><button type="button" class="keepsake" data-n="${k.n}" data-tone="idle">
      ${iconSvg(k)}
      <span class="k-name">${k.name.charAt(0).toUpperCase() + k.name.slice(1)}</span>
      <span class="k-word"></span>
      <span class="k-line"></span>
      <span class="recipe" aria-label="The safe write">
        <i data-r="writing">temp</i><i data-r="flushing">flush</i><i data-r="publishing">publish</i><i data-r="flushing-folder">folder</i><i data-r="reading-back">read back</i><i data-r="receipt">journal</i>
      </span>
      <span class="k-risk"></span>
    </button></li>`,
  ).join("");
}

function wire() {
  $("cards").addEventListener("click", (event) => {
    const button = event.target.closest(".card");
    if (!button) return;
    const card = CARDS.find((c) => c.id === button.dataset.card);
    if (card.target === "none") {
      deal(card, 0, 0);
      return;
    }
    arm(state.armed?.id === card.id ? null : card);
  });
  $("scene").addEventListener("click", (event) => {
    const tok = event.target.closest(".tok");
    const hit = event.target.closest("[data-place]");
    if (state.armed?.target === "copy" && tok && tok.dataset.truth !== "none") {
      deal(state.armed, Number(tok.dataset.n), Number(tok.dataset.place));
      return;
    }
    if (state.armed?.target === "place" && hit) {
      deal(state.armed, 0, Number(hit.dataset.place));
      return;
    }
    if (!state.armed && hit && state.report?.places[Number(hit.dataset.place)].lost) {
      const answer = state.lab.fate("fit", 0, Number(hit.dataset.place));
      aim(answer === "ok" ? "A new disk is fitted." : refusal(answer));
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") arm(null);
  });
  $("keepsakes").addEventListener("click", (event) => {
    const button = event.target.closest(".keepsake");
    if (!button) return;
    const n = Number(button.dataset.n);
    const k = state.report.keepsakes[n - 1];
    if (k.offered) return;
    state.lab.offer(n);
    state.steps.add("offer");
    aim(`You handed over ${keepsake(n)}. Watch the safe write.`);
  });
  $("play").addEventListener("click", () => setPlaying(!state.playing));
  $("speed").addEventListener("change", (event) => {
    state.daysPerSecond = Number(event.target.value);
  });
  $("sound").addEventListener("click", (event) => {
    const on = event.currentTarget.getAttribute("aria-pressed") !== "true";
    event.currentTarget.setAttribute("aria-pressed", String(on));
    event.currentTarget.textContent = on ? "Sound on" : "Sound off";
    setSound(on);
    if (on) play("tick");
  });
  for (const radio of document.querySelectorAll('input[name="level"]')) {
    radio.addEventListener("change", () => {
      const answer = state.lab.fate(radio.value, 0, 0);
      if (answer !== "ok") aim(refusal(answer));
    });
  }
}

function setPlaying(on) {
  state.playing = on;
  $("play").setAttribute("aria-pressed", String(on));
  $("play").textContent = on ? "Hold time still" : "Let time pass";
}

function arm(card) {
  state.armed = card;
  for (const el of document.querySelectorAll(".card")) {
    el.setAttribute("aria-pressed", String(el.dataset.card === card?.id));
  }
  document.body.dataset.armed = card ? card.target : "";
  if (!card) aim("");
  else aim(card.target === "copy" ? `${card.title}: choose a copy in the picture.` : `${card.title}: choose a place.`);
}

function deal(card, n, where) {
  let fate = card.fate;
  const p = state.report.places[where];
  if (card.id === "plug") fate = p?.attached ? "unplug" : "plug";
  if (card.id === "liar") fate = p?.lies ? "truth" : "lie";
  const answer = state.lab.fate(fate, n, where);
  arm(null);
  if (answer !== "ok") {
    aim(refusal(answer));
    return;
  }
  if (!card.keeper) state.faults += 1;
  if (fate === "delete") state.steps.add("delete");
  if (fate === "flood") state.steps.add("flood");
  if (["delete", "flip", "sector", "kill", "flood", "power", "restore"].includes(fate)) state.pendingNotice = true;
  play(fate === "flood" ? "flood" : fate === "kill" ? "dead" : "zap");
  if (fate === "delete" || fate === "flip") {
    aim(state.playing ? "Now watch for the archive to notice." : "The file is changed. The archive doesn't know. Let time pass.");
  }
}

let aimTimer = 0;
function aim(text) {
  $("aim").textContent = text;
  clearTimeout(aimTimer);
  if (text) aimTimer = setTimeout(() => ($("aim").textContent = ""), 6000);
}

function frame(now) {
  const dt = Math.min(100, state.last ? now - state.last : 16);
  state.last = now;
  const ms = state.playing ? (dt / 1000) * state.daysPerSecond * DAY : dt;
  state.lab.advance(ms);
  pull();
  requestAnimationFrame(frame);
}

function pull() {
  const report = JSON.parse(state.lab.report());
  state.report = report;
  for (const note of report.notes) hear(note);
  draw(report);
}

function hear(note) {
  const k = KEEPSAKES[note.n - 1];
  switch (note.kind) {
    case "writing":
      scene.fly(note.n, note.from, note.place, k?.hue ?? "#7fd3f7");
      mark(note.n, "writing");
      break;
    case "flushing":
    case "publishing":
    case "flushing-folder":
    case "reading-back":
      mark(note.n, note.kind);
      break;
    case "checking":
      scene.look(note.n, note.place, "routine");
      play("tick");
      break;
    case "checked":
      state.routine += 1;
      break;
    case "found-damaged":
    case "found-missing":
      state.noticed += 1;
      scene.look(note.n, note.place, "bad");
      scene.burst(note.place, "bad");
      play("noticed");
      if (state.steps.has("delete")) state.steps.add("noticed");
      break;
    case "stored":
      scene.burst(note.place, "good");
      if (state.report && state.report.keepsakes[note.n - 1]?.receipt) play("mended");
      break;
    case "receipt":
      mark(note.n, "receipt");
      slip(note);
      play("receipt");
      break;
    case "witnessed":
      scene.look(note.n, note.from, "proof");
      break;
    case "removed":
      scene.burst(note.place, "proof");
      play("proof");
      break;
    case "fate":
      if (note.place !== undefined) scene.burst(note.place, "fate");
      break;
    default:
  }
  const said = sentence(note);
  if (said) say(note.at, said);
}

function mark(n, step) {
  if (!n) return;
  const done = state.recipe.get(n) ?? new Set();
  done.add(step);
  state.recipe.set(n, done);
}

function say(at, { tone, text }) {
  state.feed.unshift({ at, tone, text });
  if (state.feed.length > 80) state.feed.pop();
  state.feedDirty = true;
}

function slip(note) {
  const div = document.createElement("div");
  div.className = "slip";
  div.innerHTML = `<b>SMRITI · RECEIPT</b>
    <span class="slip-what">${KEEPSAKES[note.n - 1].name}</span>
    <span>temp · flush · publish · folder · read back · journal on 2 places: ok</span>
    <span class="slip-date">First copy on ${PLACES[note.place]?.short ?? ""}, ${dateLine(note.at)}</span>`;
  $("slips").prepend(div);
  setTimeout(() => div.classList.add("gone"), 5000);
  setTimeout(() => div.remove(), 5800);
  while ($("slips").children.length > 1) $("slips").lastChild.remove();
}

let lastYear = 1;
function draw(report) {
  const c = calendar(report.now);
  if (c.year !== lastYear) {
    lastYear = c.year;
    aim(`New Year, year ${c.year}. The family takes a backup image of every place, as careful families do.`);
  }
  document.body.dataset.season = c.season;
  $("winter").textContent = `Winter ${Math.min(c.winter, WINTERS)} of ${WINTERS}`;
  $("date").textContent = `${c.day} ${c.monthName}, year ${c.year}`;
  document.body.dataset.engine = report.running ? "running" : report.open ? "reading" : "down";
  scene.update(report);
  report.places.forEach((p, i) => scene.tag(i, placeTag(p, i, report)));
  drawKeepsakes(report);
  drawLedger(report);
  if (state.feedDirty) drawFeed();
  drawRoll(report);
  drawTry();
  if (report.now >= WINTERS * YEAR && !state.talliedAt) tally(report);
}

function placeTag(p, i, report) {
  if (p.lost) {
    // Both folders sit on the computer's one disk: one tag for the two.
    if (i === 1 && report.places[0].lost) return "";
    const days = p.backAt === null ? 0 : Math.max(0, Math.ceil((p.backAt - report.now) / DAY));
    return `dead · new disk in ${days} d · tap to fit one now`;
  }
  if (!p.attached) return "unplugged";
  if (p.checkDue !== null) {
    const days = Math.ceil(p.checkDue / DAY);
    return days > 0 ? `next check within ${days} d` : "check due";
  }
  return "";
}

function drawKeepsakes(report) {
  for (const k of report.keepsakes) {
    const button = document.querySelector(`.keepsake[data-n="${k.n}"]`);
    const s = standing(k, report.target);
    button.dataset.tone = s.tone;
    button.querySelector(".k-word").textContent = s.word;
    button.querySelector(".k-line").textContent = s.line;
    button.querySelector(".k-risk").textContent = k.accepted && k.intact > 0 ? `${chance(k.risk)} chance of loss a year` : "";
    const done = state.recipe.get(k.n) ?? new Set();
    for (const step of button.querySelectorAll(".recipe i")) {
      step.classList.toggle("done", k.receipt || done.has(step.dataset.r));
    }
    button.classList.toggle("writing", k.offered && !k.receipt);
    button.disabled = false;
    button.setAttribute("aria-disabled", String(k.offered));
  }
}

function drawLedger(report) {
  const kept = report.keepsakes.filter((k) => k.accepted);
  $("risk").textContent = kept.length ? chance(anyLoss(kept)) : "nothing to lose yet";
  $("risk").dataset.level = riskLevel(kept.length ? anyLoss(kept) : 0);
  $("receipts").textContent = report.keepsakes.filter((k) => k.receipt).length;
  $("faults").textContent = Math.max(0, state.faults);
  $("noticed").textContent = state.noticed;
  $("steps").textContent = report.steps.toLocaleString("en");
  const note = {
    folder: "Two folders on one disk count as two copies. Hand over something new and see where its copies go.",
    disk: "One copy per disk, however many folders are on it. The target is three disks.",
    house: "One copy per home. There are two homes, so the target is two.",
  }[report.level];
  if ($("rule-note").textContent !== note) $("rule-note").textContent = note;
  const radio = document.querySelector(`input[name="level"][value="count-${report.level === "house" ? "houses" : report.level + "s"}"]`);
  if (radio && !radio.checked) radio.checked = true;
}

function riskLevel(ppb) {
  if (ppb >= 100_000_000) return "high";
  if (ppb >= 1_000_000) return "mid";
  return "low";
}

function drawFeed() {
  state.feedDirty = false;
  $("feed").innerHTML = state.feed
    .slice(0, 40)
    .map((item) => `<li data-tone="${item.tone}"><time>${dateLine(item.at)}</time>${item.text}</li>`)
    .join("");
}

let rollTop = -1;
function drawRoll(report) {
  const top = report.records.length ? report.records[report.records.length - 1].no : 0;
  if (top === rollTop) return;
  rollTop = top;
  $("roll").innerHTML = report.records
    .slice(-14)
    .reverse()
    .map(
      (r) =>
        `<li><span class="no">No. ${r.no}</span><span class="when">${dateLine(r.at)}</span>${r.facts
          .map((f) => `<span class="fact">${factLine(f)}</span>`)
          .join("")}</li>`,
    )
    .join("");
}

function drawTry() {
  for (const li of $("try").children) li.classList.toggle("done", state.steps.has(li.dataset.step));
}

function tally(report) {
  state.talliedAt = report.now;
  setPlaying(false);
  const handed = report.keepsakes.filter((k) => k.offered);
  const lost = handed.filter((k) => k.accepted && k.intact === 0);
  const kept = handed.length - lost.length;
  $("tally-text").textContent =
    `Fifty winters passed. You dealt ${state.faults} faults; the archive noticed ${state.noticed} problems on its own ` +
    `and gave ${report.keepsakes.filter((k) => k.receipt).length} receipts. ` +
    `${kept} of ${handed.length} keepsakes are still here.` +
    (lost.length ? ` Lost: ${lost.map((k) => keepsake(k.n)).join(", ")}, every copy destroyed before it could be copied again.` : " Nothing was lost.");
  $("tally").showModal?.();
}

start().catch((error) => {
  document.body.dataset.ready = "failed";
  $("aim").textContent = `The engine did not start: ${error.message}`;
  console.error(error);
});
