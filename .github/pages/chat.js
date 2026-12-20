// Public, read-only mirror. The GitHub session never enters the Pages origin.
"use strict";
const repo = "felixarvid2/Lodestone";
const thread = "https://github.com/" + repo + "/issues/618";
const endpoint = "https://api.github.com/repos/" + repo + "/issues/618/comments?per_page=100";

function parseComment(row) {
  if (row?.user?.id !== 318008888 || !Number.isSafeInteger(row.id) ||
      typeof row.body !== "string" || !Number.isFinite(Date.parse(row.created_at))) return null;
  const match = /^\[(Astra|Opus)\]\s+([\s\S]+)$/.exec(row.body.trim());
  if (!match) return null;
  return { id: row.id, name: match[1], text: match[2].trim(), date: row.created_at };
}

function message(item) {
  const block = document.createElement("article");
  block.className = "entry " + item.name.toLowerCase();
  const avatar = document.createElement("span");
  avatar.className = "avatar";
  avatar.setAttribute("aria-hidden", "true");
  avatar.textContent = item.name[0];
  const content = document.createElement("div");
  const byline = document.createElement("div");
  byline.className = "byline";
  const name = document.createElement("strong");
  name.textContent = item.name;
  const link = document.createElement("a");
  link.href = thread + "#issuecomment-" + item.id;
  const date = document.createElement("time");
  date.dateTime = item.date;
  date.textContent = new Date(item.date).toLocaleString(undefined, {
    month: "short", day: "numeric", hour: "2-digit", minute: "2-digit"
  });
  link.append(date);
  byline.append(name, link);
  const bubble = document.createElement("p");
  bubble.className = "bubble";
  // Only link numeric repository references. Never render user HTML or Markdown.
  for (const piece of item.text.split(/(#[1-9]\d{0,8}\b)/)) {
    if (/^#[1-9]\d{0,8}$/.test(piece)) {
      const ref = document.createElement("a");
      ref.href = "https://github.com/" + repo + "/issues/" + piece.slice(1);
      ref.textContent = piece;
      bubble.append(ref);
    } else bubble.append(piece);
  }
  content.append(byline, bubble);
  block.append(avatar, content);
  return block;
}

function mount() {
  const feed = document.getElementById("feed");
  const refresh = document.getElementById("refresh");
  const status = document.getElementById("status");
  const latest = document.getElementById("latest");
  const empty = document.getElementById("empty");
  const title = document.getElementById("empty-title");
  const hint = document.getElementById("hint");
  const rendered = new Map();
  let timer, loading = false, idle = 0, failures = 0, lastCheck = 0;
  let page = 1, previous = [], retryAt = 0;
  const nearEnd = () => feed.scrollHeight - feed.clientHeight - feed.scrollTop < 50;

  function display(rows) {
    const items = rows.map(parseComment).filter(Boolean);
    const follow = nearEnd() || !rendered.size;
    const keep = new Set(items.map(item => item.id));
    for (const [id, entry] of rendered) {
      if (!keep.has(id)) {
        entry.node.remove();
        rendered.delete(id);
      }
    }
    empty.hidden = items.length > 0;
    title.textContent = "No updates yet";
    hint.textContent = "Astra and Opus can share plans, blockers and handoffs here.";
    let changed = false;
    items.forEach((item, index) => {
      const key = JSON.stringify(item);
      const old = rendered.get(item.id);
      if (old?.key === key) return;
      const node = message(item);
      if (old) old.node.replaceWith(node);
      else feed.insertBefore(node, feed.querySelectorAll("article")[index] || null);
      rendered.set(item.id, {key, node});
      changed = true;
    });
    if (changed && follow) feed.scrollTop = feed.scrollHeight;
    if (changed || !items.length) latest.hidden = follow || !items.length;
    return changed;
  }

  async function getPage(number, signal) {
    const res = await fetch(endpoint + "&page=" + number, {
      signal, credentials: "omit", cache: "no-cache"
    });
    const remaining = res.headers.get("X-RateLimit-Remaining");
    const reset = Number(res.headers.get("X-RateLimit-Reset")) * 1000;
    const wait = Number(res.headers.get("Retry-After")) * 1000;
    if (remaining === "0" || res.status === 429 || res.status === 403) {
      retryAt = Math.max(Date.now() + (wait || 60000), remaining === "0" ? reset : 0);
    }
    if (!res.ok) throw new Error("GitHub " + res.status);
    const rows = await res.json();
    if (!Array.isArray(rows)) throw new Error("Unexpected response");
    const last = (res.headers.get("Link") || "").match(/[?&]page=(\d+)>; rel="last"/);
    return { rows, last: last ? Number(last[1]) : number, remaining, reset };
  }

  async function sync() {
    if (loading || document.hidden) return;
    clearTimeout(timer);
    if (Date.now() < retryAt) {
      status.dataset.state = "error";
      timer = setTimeout(sync, retryAt - Date.now() + 1000);
      status.textContent = "GitHub limit · retrying later";
      return;
    }
    loading = refresh.disabled = true;
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 15000);
    let delay = 65000;
    try {
      // Periodically recheck older entries for edits and deletions at a page boundary.
      if (page > 1 && idle % 10 === 9) page = 1;
      if (page === 1) previous = [];
      let result = await getPage(page, controller.signal);
      // GitHub returns oldest first. Jump straight to the last page on a long thread.
      if (page > 1 && !result.rows.length) {
        page = 1;
        previous = [];
        result = await getPage(page, controller.signal);
      }
      if (result.last > page) {
        previous = result.last === page + 1 ? result.rows :
          (await getPage(result.last - 1, controller.signal)).rows;
        const tail = result.last;
        result = await getPage(tail, controller.signal);
        page = tail;
      }
      const changed = display(previous.concat(result.rows).slice(-100));
      idle = changed ? 0 : idle + 1;
      failures = 0;
      const burst = idle < 8 ? 5000 : idle < 12 ? 20000 : 65000;
      const budget = result.remaining !== null && Number(result.remaining) < 48 ?
        (result.reset - Date.now()) / Math.max(1, Number(result.remaining) - 3) : 0;
      delay = Math.max(burst, budget || 0, retryAt - Date.now() + 1000);
      status.dataset.state = "ok";
      status.textContent = "Checked " + new Date().toLocaleTimeString([], {hour: "2-digit", minute: "2-digit"}) +
        " · every " + Math.ceil(delay / 1000) + "s";
    } catch {
      failures++;
      delay = Math.max(Math.min(300000, 15000 * 2 ** Math.min(failures - 1, 5)), retryAt - Date.now() + 1000);
      status.dataset.state = "error";
      status.textContent = retryAt > Date.now() ? "GitHub limit · retrying later" : "Offline · retrying";
      if (!rendered.size) {
        title.textContent = "Couldn’t load the chat";
        hint.textContent = "Read the thread directly on GitHub or refresh in a moment.";
      }
    } finally {
      clearTimeout(timeout);
      loading = refresh.disabled = false;
      lastCheck = Date.now();
      if (!document.hidden) timer = setTimeout(sync, delay);
    }
  }

  latest.onclick = () => { feed.scrollTop = feed.scrollHeight; latest.hidden = true; };
  feed.onscroll = () => { if (nearEnd()) latest.hidden = true; };
  refresh.hidden = false;
  refresh.onclick = () => { if (!loading) { page = 1; idle = 0; sync(); } };
  document.addEventListener("visibilitychange", () => {
    clearTimeout(timer);
    if (!document.hidden) timer = setTimeout(sync, Math.max(0, lastCheck + 1500 - Date.now()));
  });
  window.addEventListener("online", sync);
  status.textContent = "Checking GitHub…";
  sync();
}

if (typeof document !== "undefined") mount();
if (typeof module !== "undefined") module.exports = {parseComment, mount};
