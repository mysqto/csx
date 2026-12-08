// The demo csx must print what the extension parses. Run from csx-tabs:
// node --test ../demo/demo.test.ts
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { parseReport } from "../csx-tabs/src/lib/rows.ts";
import { parseTerminals } from "../csx-tabs/src/lib/terminals.ts";

const CSX = fileURLToPath(new URL("csx", import.meta.url));
const run = (...args: string[]) =>
  execFileSync(CSX, args, { encoding: "utf8" });

test("all tabs: agent and plain rows, no closed sessions", () => {
  const r = parseReport(run("tabs", "--json"));
  assert.equal(r.rows.length, 9);
  assert.equal(r.rows.filter((row) => row.agent).length, 5);
  assert.deepEqual(r.closed, []);
  assert.deepEqual(r.warnings, []);
});

test("AI sessions: agent rows and closed sessions with recent times", () => {
  const r = parseReport(
    run(
      "tabs",
      "--json",
      "--agents",
      "--closed",
      "--closed-limit",
      "200",
      "--automated",
    ),
  );
  assert.equal(r.rows.length, 5);
  assert.ok(r.rows.every((row) => row.agent));
  assert.equal(r.closed.length, 4);
  const busy = r.rows[0].agent!;
  assert.equal(busy.status, "busy");
  const ago = Date.now() - busy.updated_at!;
  assert.ok(ago >= 30_000 && ago < 120_000, `updated ${ago} ms ago`);
  assert.ok(r.closed.every((c) => c.updated_at && c.updated_at < Date.now()));
});

test("terminals, focus, open and other calls", () => {
  assert.deepEqual(
    parseTerminals(run("tabs", "terminals", "--json")).map((t) => t.id),
    ["ghostty", "iterm2", "rex"],
  );
  assert.equal(run("tabs", "focus", "--", "rex:demo/w1/b1"), "");
  assert.equal(
    run("tabs", "open", "--terminal", "rex", "--", "codex", "x"),
    "",
  );
  assert.throws(() => run("sync"));
});
