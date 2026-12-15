"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi } = require("./harness.js");

function client() {
  const sandbox = {
    window: { location: { search: "", protocol: "file:" } },
    sessionStorage: { getItem: () => null },
    URLSearchParams,
    URL,
    setInterval: () => 1,
    clearInterval() {}
  };
  vm.runInNewContext(readUi("js/api.js"), sandbox, { filename: "api.js" });
  return sandbox.window.RYTM.api;
}

async function preview() {
  const api = client();
  api.enablePreviewMode();
  const track = (await api.getQueue()).items[0];
  const tracks = ["first", "second", "third"].map(title => ({ ...track, title }));
  await api.updateQueue({ tracks, play_now: true });
  return api;
}

const names = (queue) => Array.from(queue.items, t => t.title);

test("queue requests address an exact row and keep revision zero", async () => {
  const api = client();
  const calls = [];
  api.rawRequest = async (method, path, body) => calls.push([method, path, body && JSON.parse(JSON.stringify(body))]);
  await api.playQueueIndex(2, 0);
  await api.reorderQueue(1, 0, 0);
  await api.removeQueueIndex(1, 0);
  await api.undoQueueRemoval(1);
  await api.removeQueueIndex(4);
  assert.deepEqual(calls, [
    ["POST", "/api/player/queue/jump", { index: 2, revision: 0 }],
    ["PUT", "/api/player/queue", { from_index: 1, to_index: 0, revision: 0 }],
    ["DELETE", "/api/player/queue/1?revision=0", undefined],
    ["POST", "/api/player/queue/undo", { revision: 1 }],
    ["DELETE", "/api/player/queue/4", undefined]
  ]);
});

test("preview keeps the right occurrence and the playhead through reorder, remove and undo", async () => {
  const api = await preview();
  const rev = (await api.getQueue()).revision;
  const snap = await api.playQueueIndex(1, rev);
  assert.equal(snap.current_track.title, "second");
  assert.equal(snap.queue.current_index, 1);
  await api.seek(3210);
  const moved = await api.reorderQueue(1, 2, rev);
  assert.deepEqual(names(moved), ["first", "third", "second"]);
  assert.equal(moved.current_index, 2);
  await assert.rejects(api.playQueueIndex(1, rev), /queue_changed/);
  await assert.rejects(api.reorderQueue(1, 0, rev), /queue_changed/);
  await assert.rejects(api.removeQueueIndex(0, rev), /queue_changed/);
  const removed = await api.removeQueueIndex(0, moved.revision);
  assert.equal(removed.current_index, 1);
  const receipt = removed.revision;
  const restored = await api.undoQueueRemoval(receipt);
  assert.deepEqual(names(restored), ["first", "third", "second"]);
  assert.equal(restored.current_index, 2);
  assert.equal(snap.position_ms, 3210);
  await assert.rejects(api.undoQueueRemoval(receipt), /queue_changed/);
});

test("an intervening edit invalidates preview undo, including another copy of the same song", async () => {
  const api = await preview();
  const queue = await api.getQueue();
  const { revision } = await api.removeQueueIndex(2, queue.revision);
  await api.playNext(queue.items[0]);
  await assert.rejects(api.undoQueueRemoval(revision), /queue_changed/);
  assert.deepEqual(names(queue), ["first", "first", "second"]);
});

test("restoring the only song does not start it", async () => {
  const api = await preview();
  const track = (await api.getQueue()).items[0];
  await api.updateQueue({ tracks: [track], play_now: true });
  const q = await api.removeQueueIndex(0);
  const restored = await api.undoQueueRemoval(q.revision);
  assert.equal(restored.current_index, 0);
  assert.deepEqual(names(restored), ["first"]);
  assert.equal((await api.getPlayerState()).status.state, "stopped");
});
