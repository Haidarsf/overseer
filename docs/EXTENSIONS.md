# Extensions (experimental)

Extensions add panels to an **Extensions** page. The API may change between releases.

An extension is a small web page. It runs in a sandboxed frame: it gets the session list from Overseer and can show a message, but it can't read files, use the network or call any of Overseer's commands. Extensions are off by default.

> Overseer 0.3 and older loaded .NET libraries from `~/.overseer/plugins`. Those don't work any more.

## Write one

1. Make a folder `~/.overseer/extensions/session-count` with an `index.html`:

```html
<!doctype html>
<p id="count"></p>
<script src="count.js"></script>
```

2. Put the script next to it, in `count.js`:

```js
addEventListener('message', (e) => {
  if (e.data.type !== 'sessions') return;
  document.body.style.color = e.data.theme === 'dark' ? '#eee' : '#222';
  document.getElementById('count').textContent = `${e.data.sessions.length} sessions`;
});
```

3. In Overseer, turn on **Settings → Notifications and window → Show extensions**, then open **Extensions** in the sidebar.

Scripts, styles, images (`.png`, `.jpg`, `.svg`), `.json` and `.woff2` fonts can be loaded from the extension's own folder.

## Messages

Overseer sends this when the page loads and whenever something changes:

| Field | |
| --- | --- |
| `type` | `"sessions"` |
| `theme` | `"dark"` or `"light"` |
| `sessions` | Top-level sessions, live first, newest first. Each has `title`, `project`, `state`, `live`, `note` (what it's doing), `context` and `tokens`. With **Hide private info** on, the private parts are already replaced. |

An extension can show a message in Overseer:

```js
parent.postMessage({ toast: 'Saved', ok: true }, '*');
```

Need more than that? Open an issue, so it can go through the same safety checks as the rest of the app.
