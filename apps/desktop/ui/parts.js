// The parts the window is built from: elements, icons, marks, buttons, the
// menu and the confirmation sheet. They draw what they are given and decide
// nothing; the decisions are in logic.js, the words in i18n.js.
//
// Loaded by index.html after i18n.js and before app.js.
(() => {
  "use strict";

  const t = window.I18N.t;
  const SVG_NS = "http://www.w3.org/2000/svg";

  // h("div", { class: "x", text: "…", onclick }, child, …): build DOM without
  // ever parsing strings as markup; runtime text only reaches textContent.
  function h(tag, props, ...children) {
    const node = document.createElement(tag);
    if (props) {
      for (const [key, value] of Object.entries(props)) {
        if (value === undefined || value === null || value === false) continue;
        if (key === "class") node.className = value;
        else if (key === "text") node.textContent = value;
        else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
        else if (key === "disabled" || key === "hidden" || key === "open") node[key] = Boolean(value);
        else node.setAttribute(key, value === true ? "" : String(value));
      }
    }
    for (const child of children.flat()) {
      if (child === undefined || child === null || child === false) continue;
      node.append(child);
    }
    return node;
  }

  function svg(tag, attrs) {
    const node = document.createElementNS(SVG_NS, tag);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, String(value));
    return node;
  }

  function icon(name, extra) {
    const pic = svg("svg", { class: `icon${extra ? ` ${extra}` : ""}`, "aria-hidden": "true" });
    pic.append(svg("use", { href: `#i-${name}` }));
    return pic;
  }

  // One set of marks for the whole window: a shape, a colour and a word.
  // Trust: claimed, pass, fail, inconclusive, confirmed, rejected, waiting.
  // Control: agent, user, moving, frozen; and the states where nobody is in
  // control: busy, off, failed.
  function mark(kind, options) {
    const { text, plain, title } = options || {};
    return h(
      "span",
      { class: `mark ${kind}${plain ? " plain" : ""}`, title: title || t(`mark.${kind}.title`) },
      icon(`m-${kind}`),
      h("span", { class: "word", text: text || t(`mark.${kind}`) }),
    );
  }

  // The same shape without the word on the page; it is there for a screen
  // reader and on hover. Only beside something that says it in words.
  function markIcon(kind, title) {
    const pic = icon(`m-${kind}`);
    return h("span", { class: `mark-icon ${kind}`, role: "img", "aria-label": title || t(`mark.${kind}`), title: title || t(`mark.${kind}`) }, pic);
  }

  // kind: "primary", "danger", "quiet" or nothing. `symbol` puts an icon in
  // front; `bare` leaves the word to the screen reader and the hover text.
  function button(label, onclick, options) {
    const { kind, symbol, bare, small, ...rest } = options || {};
    return h(
      "button",
      {
        class: ["button", kind, small ? "small" : "", bare ? "bare" : ""].filter(Boolean).join(" "),
        type: "button",
        title: bare ? label : undefined,
        "aria-label": bare ? label : undefined,
        onclick,
        ...rest,
      },
      symbol ? icon(symbol) : null,
      bare ? null : h("span", { text: label }),
    );
  }

  function segmented(label, choices, chosen, onpick) {
    return h(
      "div",
      { class: "segmented", role: "group", "aria-label": label },
      ...choices.map((choice) =>
        h("button", {
          type: "button",
          class: "segment",
          "aria-pressed": String(choice.value === chosen),
          title: choice.title,
          text: choice.label,
          onclick: () => onpick(choice.value),
        }),
      ),
    );
  }

  // A choice in a row of filters: its name and the native menu.
  function choice(label, value, options, onchange, field) {
    const select = h("select", { "data-field": field, onchange: (event) => onchange(event.target.value) });
    for (const [id, text] of options) {
      const option = h("option", { value: id, text });
      option.selected = id === value;
      select.append(option);
    }
    return h("label", { class: "choice" }, h("span", { class: "choice-name", text: label }), select);
  }

  function facts(pairs) {
    const node = h("dl", { class: "facts" });
    for (const [term, value] of pairs) {
      if (value === undefined || value === null || value === "") continue;
      node.append(h("dt", { text: term }), h("dd", null, value instanceof Node ? value : document.createTextNode(String(value))));
    }
    return node;
  }

  function section(title, ...children) {
    return h("section", { class: "block" }, title ? h("h3", { class: "block-title", text: title }) : null, ...children);
  }

  function empty(symbol, title, sub, ...more) {
    return h("div", { class: "empty-state" }, icon(symbol), h("div", { class: "title", text: title }), sub ? h("p", { class: "sub", text: sub }) : null, ...more);
  }

  function copyText(text, done) {
    if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(text).then(done, () => {});
  }

  function copyButton(value, label) {
    const copy = button(t("copy"), () => copyText(value, () => (copy.lastChild.textContent = t("copied"))), { small: true, "aria-label": `${t("copy")}: ${label}` });
    return copy;
  }

  // A long value whole, selectable, with a button that copies it.
  function copyable(value, label) {
    return h("div", { class: "copyable" }, h("code", { text: value }), copyButton(value, label));
  }

  // The same for a value that is only recognised, not read: its beginning on
  // the page, the whole of it on hover and in what is copied.
  function shortened(value, short, label) {
    const node = copyable(value, label);
    node.firstChild.textContent = short;
    node.firstChild.title = value;
    node.firstChild.setAttribute("aria-label", value);
    return node;
  }

  // A menu under a button. It hangs on the document, not on the view, so a
  // redraw of the view does not take it away. Items: {label, run, danger,
  // disabled, note} or null for a line between two groups.
  let openMenu = null;
  function closeMenu(refocus) {
    if (!openMenu) return;
    const { node, opener } = openMenu;
    openMenu = null;
    node.remove();
    opener.setAttribute("aria-expanded", "false");
    if (refocus && document.contains(opener)) opener.focus();
  }

  function menuButton(label, items, options) {
    const opener = button(label, () => {
      if (openMenu) {
        closeMenu(true);
        return;
      }
      const node = h("div", { class: "menu", role: "menu", "aria-label": label });
      for (const item of items()) {
        if (!item) {
          if (node.lastChild && node.lastChild.className !== "menu-line") node.append(h("div", { class: "menu-line", role: "separator" }));
          continue;
        }
        node.append(
          h(
            "button",
            {
              class: `menu-item${item.danger ? " danger" : ""}`,
              type: "button",
              role: "menuitem",
              disabled: item.disabled,
              onclick: () => {
                closeMenu(true);
                item.run();
              },
            },
            h("span", { text: item.label }),
            item.note ? h("span", { class: "sub", text: item.note }) : null,
          ),
        );
      }
      if (node.lastChild && node.lastChild.className === "menu-line") node.lastChild.remove();
      node.addEventListener("keydown", (event) => {
        const all = [...node.querySelectorAll(".menu-item:not([disabled])")];
        const at = all.indexOf(document.activeElement);
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          all[(at + (event.key === "ArrowDown" ? 1 : -1) + all.length) % all.length].focus();
        } else if (event.key === "Escape" || event.key === "Tab") {
          event.preventDefault();
          event.stopPropagation();
          closeMenu(true);
        }
      });
      document.body.append(node);
      const at = opener.getBoundingClientRect();
      node.style.top = `${Math.min(at.bottom + 4, window.innerHeight - node.offsetHeight - 8)}px`;
      node.style.left = `${Math.max(8, Math.min(at.right - node.offsetWidth, window.innerWidth - node.offsetWidth - 8))}px`;
      opener.setAttribute("aria-expanded", "true");
      openMenu = { node, opener };
      const first = node.querySelector(".menu-item:not([disabled])");
      if (first) first.focus();
    }, { "aria-haspopup": "menu", "aria-expanded": "false", ...(options || {}) });
    return opener;
  }

  document.addEventListener("pointerdown", (event) => {
    if (openMenu && !openMenu.node.contains(event.target) && !openMenu.opener.contains(event.target)) closeMenu(false);
  });
  window.addEventListener("resize", () => closeMenu(false));

  // The question before something that ends, loses or grants: what it acts
  // on, what it does, whether it can be taken back, and a button that names
  // the act. Esc and Cancel leave everything as it was.
  // `body`: what is read or filled in first. `check`: says what is wrong with
  // what was filled in (a list of sentences); the sheet then stays. Without
  // `run` there is nothing to do but to read. `attempt` in place of `run`:
  // does it while the sheet waits, and answers with what went wrong as such a
  // list; it is given a function that says whether the sheet is still there.
  function sheet({ title, effects, undo, label, danger, run, body, wide, check, attempt }) {
    const cancel = button(t(run || attempt ? "sheet.cancel" : "sheet.close"), () => node.close());
    const wrong = h("ul", { class: "problem", role: "alert", hidden: true });
    const complain = (problems) => {
      wrong.replaceChildren(...problems.map((text) => h("li", { text })));
      wrong.hidden = problems.length === 0;
      wrong.classList.remove("stale");
      return problems.length > 0;
    };
    const submit = async () => {
      if (go.disabled || complain(check ? check() : [])) return;
      if (attempt) {
        go.disabled = true;
        go.lastChild.textContent = t("action.working");
        const problems = await attempt(() => node.open);
        go.disabled = false;
        go.lastChild.textContent = label;
        if (!node.open || complain(problems)) return;
      }
      node.close();
      if (run) run();
    };
    const go = run || attempt ? button(label, submit, { kind: danger ? "primary danger" : "primary" }) : null;
    const node = h(
      "dialog",
      { class: `sheet${wide ? " wide" : ""}`, "aria-label": title },
      h("h2", { text: title }),
      body || null,
      effects && effects.length > 0 ? h("ul", { class: "effects" }, ...effects.map((text) => h("li", { text }))) : null,
      undo ? h("p", { class: "undo", text: undo }) : null,
      wrong,
      h("div", { class: "sheet-actions" }, cancel, go),
    );
    node.addEventListener("keydown", (event) => {
      if (go && event.key === "Enter" && event.target.tagName === "INPUT" && !event.isComposing) {
        event.preventDefault();
        submit();
      }
    });
    // What was wrong is about what was typed before. It fades when that is
    // changed, and keeps its place, so that no field moves under the hand.
    node.addEventListener("input", () => wrong.classList.add("stale"));
    node.addEventListener("close", () => node.remove());
    document.body.append(node);
    node.showModal();
    const first = body && body.querySelector("input, select, [tabindex='0']");
    (first || (danger || !go ? cancel : go)).focus();
  }

  // The fields of a sheet that asks for something. `form` keeps what was
  // typed, so that a sheet opened again after a refusal has it. A field:
  // {key, label, hint, options, placeholder, shown, path}; `shown(form)` says
  // whether it matters with what the others say; `path`: a file dropped on
  // the window while the sheet is open goes here.
  let fieldCount = 0;
  function formFields(form, fields) {
    const rows = fields.map((field) => {
      const id = `field-${(fieldCount += 1)}`;
      const keep = (event) => {
        form[field.key] = event.target.value;
        settle();
      };
      let control;
      if (field.options) {
        control = h("select", { id, onchange: keep });
        for (const [value, text] of field.options) {
          const option = h("option", { value, text });
          option.selected = value === form[field.key];
          control.append(option);
        }
      } else {
        control = h("input", { class: "mono", type: "text", id, autocomplete: "off", spellcheck: "false", placeholder: field.placeholder, "data-path": Boolean(field.path), oninput: keep });
        control.value = form[field.key] || "";
      }
      const parts = [h("label", { for: id, text: field.label }), h("div", { class: "field" }, control, field.hint ? h("span", { class: "sub small", text: field.hint }) : null)];
      return { field, parts };
    });
    function settle() {
      for (const { field, parts } of rows) for (const part of parts) part.hidden = Boolean(field.shown && !field.shown(form));
    }
    settle();
    return h("div", { class: "cred-form" }, ...rows.flatMap((row) => row.parts));
  }

  window.SysembleParts = { h, svg, icon, mark, markIcon, button, segmented, choice, facts, section, empty, copyText, copyButton, copyable, shortened, menuButton, closeMenu, sheet, formFields };
})();
