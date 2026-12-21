import test from "node:test";
import assert from "node:assert/strict";

import { createAsyncGuard } from "../src/app/async.js";

test("starting a newer request makes the first token stale", () => {
  const guard = createAsyncGuard();
  const first = guard.begin();
  const second = guard.begin();

  assert.equal(first(), false);
  assert.equal(second(), true);
});

test("the latest token stays current until another request begins", () => {
  const guard = createAsyncGuard();
  const second = guard.begin();
  assert.equal(second(), true);
  assert.equal(second(), true);

  const third = guard.begin();
  assert.equal(second(), false);
  assert.equal(third(), true);
});
