// Run with `npm test` (builds the TypeScript first).
// `codeto3d docs`: the cheatsheet, the quickstart and the API topics from guide/reference.md.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ALIASES, guide } from "../dist/guide.js";

const text = (topic) => {
  const g = guide(topic);
  assert.ok("text" in g, `docs ${topic ?? ""}: ${g.error}`);
  return g.text;
};

test("the cheatsheet ends with the list of topics", () => {
  const sheet = text(undefined);
  assert.match(sheet, /^# codeto3d cheatsheet/);
  assert.match(sheet, /## Topics[\s\S]*\bpaint\b[\s\S]*\brigging\b/);
});

test("the quickstart is there", () => {
  assert.match(text("quickstart"), /^# codeto3d quickstart/);
});

test("every alias names a topic heading", () => {
  for (const [alias, slug] of Object.entries(ALIASES)) {
    const body = text(alias);
    const heading = body.split("\n")[0];
    const words = slug.split("-");
    assert.ok(words.every((w) => heading.toLowerCase().includes(w)), `alias ${alias} -> ${slug} printed "${heading}"`);
  }
});

test("a word of a heading finds it; a wrong word lists the topics", () => {
  assert.match(text("paint"), /^\*\*Paint:\*\*/);
  assert.match(text("Ropes"), /^\*\*Ropes, chains and straps:\*\*/);
  const g = guide("no-such-topic");
  assert.ok("error" in g);
  assert.match(g.error, /no topic "no-such-topic"[\s\S]*primitives/);
});
