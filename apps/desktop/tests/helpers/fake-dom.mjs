// Shared minimal DOM shim for frontend view tests.

function classListFor(node) {
  const read = () => new Set(String(node.className).split(/\s+/).filter(Boolean));
  const write = (set) => {
    node.className = [...set].join(" ");
  };
  return {
    add(...names) {
      const set = read();
      for (const name of names) set.add(name);
      write(set);
    },
    remove(...names) {
      const set = read();
      for (const name of names) set.delete(name);
      write(set);
    },
    contains(name) {
      return read().has(name);
    },
    toggle(name, force) {
      const set = read();
      let enabled;
      if (force === undefined) enabled = !set.has(name);
      else enabled = Boolean(force);
      if (enabled) set.add(name);
      else set.delete(name);
      write(set);
      return enabled;
    },
  };
}

function attributeValue(node, name) {
  if (name.startsWith("data-")) {
    const key = name
      .slice(5)
      .replace(/-([a-z])/g, (_, character) => character.toUpperCase());
    if (key in node.dataset) return node.dataset[key];
  }
  if (name === "class") return node.className;
  if (name === "value") return node.value;
  if (name in node.attributes) return node.attributes[name];
  return null;
}

function matchesCompound(node, compound) {
  if (!(node instanceof FakeNode)) return false;
  if (compound === "*") return true;
  const tagMatch = compound.match(/^[a-zA-Z][\w-]*/);
  let rest = compound;
  if (tagMatch) {
    if (node.tagName.toLowerCase() !== tagMatch[0].toLowerCase()) return false;
    rest = compound.slice(tagMatch[0].length);
  }
  while (rest.length) {
    const token = rest.match(/^([.#][\w-]+|\[[^\]]+\])/);
    if (!token) return false;
    const part = token[0];
    rest = rest.slice(part.length);
    if (part.startsWith(".")) {
      if (!String(node.className).split(/\s+/).includes(part.slice(1))) return false;
    } else if (part.startsWith("#")) {
      if (attributeValue(node, "id") !== part.slice(1)) return false;
    } else {
      const body = part.slice(1, -1).trim();
      const equals = body.match(/^([^=\s]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s]+))$/);
      if (equals) {
        const name = equals[1];
        const expected = equals[2] ?? equals[3] ?? equals[4] ?? "";
        if (attributeValue(node, name) !== expected) return false;
      } else if (attributeValue(node, body) === null) {
        return false;
      }
    }
  }
  return true;
}

function matchesSelector(node, selector) {
  if (!(node instanceof FakeNode)) return false;
  return String(selector)
    .split(",")
    .map((part) => part.trim())
    .filter(Boolean)
    .some((part) => matchesCompound(node, part));
}

function collectMatches(node, selector, found = []) {
  if (!(node instanceof FakeNode)) return found;
  for (const child of node.children) {
    if (matchesSelector(child, selector)) found.push(child);
    collectMatches(child, selector, found);
  }
  return found;
}

export class FakeNode {
  constructor(tag) {
    this.tagName = tag;
    this.children = [];
    this.attributes = {};
    this.listeners = new Map();
    this.dataset = {};
    this.className = "";
    this.textContent = "";
    this.value = "";
    this.disabled = false;
    this.checked = false;
    this.hidden = false;
    this.clientWidth = 600;
    this.width = 0;
    this.height = 0;
    this.style = { width: "", setProperty() {}, removeProperty() {} };
    this.classList = classListFor(this);
  }

  append(...nodes) {
    for (const node of nodes.flat()) {
      if (node === null || node === undefined || node === false) continue;
      if (node instanceof FakeNode || node instanceof FakeText) this.children.push(node);
      else this.children.push(new FakeText(String(node)));
    }
  }

  replaceChildren(...nodes) {
    this.children = [];
    this.append(...nodes);
  }

  contains(node) {
    if (this === node) return true;
    return this.children.some((child) => child instanceof FakeNode && child.contains(node));
  }

  addEventListener(type, listener) {
    if (typeof listener !== "function") return;
    const list = this.listeners.get(type) ?? [];
    if (!list.includes(listener)) list.push(listener);
    this.listeners.set(type, list);
  }

  removeEventListener(type, listener) {
    const list = this.listeners.get(type);
    if (!list) return;
    const index = list.indexOf(listener);
    if (index >= 0) list.splice(index, 1);
  }

  dispatchEvent(event) {
    const payload = typeof event === "string" ? { type: event } : event;
    if (!payload.target) payload.target = this;
    payload.currentTarget = this;
    if (!payload.preventDefault) {
      payload.preventDefault = () => {
        payload.defaultPrevented = true;
      };
    }
    const list = [...(this.listeners.get(payload.type) ?? [])];
    for (const listener of list) listener.call(this, payload);
    return !payload.defaultPrevented;
  }

  click() {
    return this.dispatchEvent({ type: "click" });
  }

  matches(selector) {
    return matchesSelector(this, selector);
  }

  querySelectorAll(selector) {
    return collectMatches(this, selector);
  }

  querySelector(selector) {
    return this.querySelectorAll(selector)[0] ?? null;
  }

  setAttribute(name, value) {
    const text = String(value);
    this.attributes[name] = text;
    if (name === "value") this.value = text;
    if (name === "class") this.className = text;
    if (name.startsWith("data-")) {
      const key = name
        .slice(5)
        .replace(/-([a-z])/g, (_, character) => character.toUpperCase());
      this.dataset[key] = text;
    }
  }

  removeAttribute(name) {
    delete this.attributes[name];
    if (name === "class") this.className = "";
    if (name === "value") this.value = "";
    if (name.startsWith("data-")) {
      const key = name
        .slice(5)
        .replace(/-([a-z])/g, (_, character) => character.toUpperCase());
      delete this.dataset[key];
    }
  }

  getContext() {
    return {
      setTransform() {},
      clearRect() {},
      fillRect() {},
      beginPath() {},
      moveTo() {},
      lineTo() {},
      stroke() {},
      fillText() {},
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 1,
      globalAlpha: 1,
      font: "",
    };
  }
}

export class FakeText {
  constructor(text) {
    this.textContent = text;
  }
}

export function installFakeDom() {
  globalThis.Node = FakeNode;
  const documentElement = new FakeNode("html");
  globalThis.document = {
    documentElement,
    createElement: (tag) => new FakeNode(tag),
    createTextNode: (text) => new FakeText(text),
    getElementById: () => null,
    querySelectorAll: (selector) => collectMatches(documentElement, selector),
    querySelector: (selector) => collectMatches(documentElement, selector)[0] ?? null,
    dispatchEvent() {},
  };
  globalThis.getComputedStyle = () => ({ getPropertyValue: () => "#2a4036" });
  globalThis.window = {
    location: { search: "", href: "http://localhost:1420/" },
    devicePixelRatio: 1,
    addEventListener() {},
    removeEventListener() {},
    dispatchEvent() {},
    matchMedia: () => ({ matches: false, addEventListener() {} }),
    history: { replaceState() {} },
  };
}

export function findByClass(node, className) {
  if (!(node instanceof FakeNode)) return null;
  if (String(node.className).split(/\s+/).includes(className)) return node;
  for (const child of node.children) {
    const found = findByClass(child, className);
    if (found) return found;
  }
  return null;
}

export function countByClass(node, className) {
  if (!(node instanceof FakeNode)) return 0;
  let total = String(node.className).split(/\s+/).includes(className) ? 1 : 0;
  for (const child of node.children) total += countByClass(child, className);
  return total;
}

export function collectByClass(node, className) {
  const found = [];
  if (!(node instanceof FakeNode)) return found;
  if (String(node.className).split(/\s+/).includes(className)) found.push(node);
  for (const child of node.children) found.push(...collectByClass(child, className));
  return found;
}

export function nodeText(node) {
  if (node instanceof FakeText) return node.textContent;
  if (!(node instanceof FakeNode)) return String(node ?? "");
  return node.children.map(nodeText).join("");
}

export function findButton(node, text) {
  if (!(node instanceof FakeNode)) return null;
  if (node.tagName === "button" && nodeText(node) === text) return node;
  for (const child of node.children) {
    const found = findButton(child, text);
    if (found) return found;
  }
  return null;
}

export function findByTag(node, tagName) {
  const found = [];
  if (!(node instanceof FakeNode)) return found;
  if (node.tagName === tagName) found.push(node);
  for (const child of node.children) found.push(...findByTag(child, tagName));
  return found;
}
