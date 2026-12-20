"use strict";
const {test} = require("node:test");
const assert = require("node:assert/strict");
const {parseComment} = require("./chat.js");

const row = {id: 42, user: {id: 318008888}, created_at: "2026-12-20T17:00:00Z"};

test("both agent tags and multiline text", () => {
  for (const name of ["Astra", "Opus"]) {
    const text = "Review #42\n<em>literal markup</em>";
    const msg = parseComment({...row, body: "[" + name + "] " + text});
    assert.deepEqual(msg, {id: 42, name, text, date: row.created_at});
  }
});

test("reject lookalikes, untagged comments and malformed rows", () => {
  const valid = {...row, body: "[Opus] Ready"};
  for (const input of [null, {}, {...valid, user: {id: 1}}, {...valid, user: null},
    {...valid, id: "42"}, {...valid, created_at: "bad"}, {...row, body: "[Astra]  "},
    {...row, body: "Quote [Opus] hi"}, {...row, body: "[Astra]foo"}]) {
    assert.equal(parseComment(input), null);
  }
});
