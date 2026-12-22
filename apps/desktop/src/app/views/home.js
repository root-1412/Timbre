import { h, retryDashboard } from "../dom.js";
import { setTab } from "../router.js";

function mark() {
  return h(
    "span",
    { class: "home-mark", "aria-hidden": "true" },
    h("i", {}),
    h("i", {}),
    h("i", {}),
    h("i", {}),
    h("i", {}),
  );
}

function action(label, caption, tab) {
  return h(
    "button",
    {
      class: "home-action",
      type: "button",
      "data-tab": tab,
      onClick: () => setTab(tab),
    },
    h(
      "span",
      { class: "home-action-copy" },
      h("span", { class: "home-action-label" }, label),
      caption ? h("span", { class: "home-action-caption" }, caption) : null,
    ),
    h("span", { class: "home-action-arrow", "aria-hidden": "true" }, "→"),
  );
}

export function render(container, appState = {}) {
  const errorNotice = appState.error
    ? h(
        "div",
        { class: "notice error-notice home-error", role: "alert" },
        h("p", {}, appState.error),
        h(
          "button",
          { class: "secondary", type: "button", onClick: retryDashboard },
          "Retry",
        ),
      )
    : null;

  container.replaceChildren(
    h(
      "section",
      { class: "home" },
      h(
        "div",
        { class: "home-center" },
        mark(),
        h("h1", { class: "home-title" }, "Timbre"),
        h("p", { class: "home-subtitle" }, "Your local audio workspace"),
      ),
      errorNotice,
      h(
        "div",
        { class: "home-actions" },
        action("Start a project", "Mix stems on one clock", "mixer"),
        action("Edit audio", "Trim, fade, and export", "editor"),
        action("Clean audio", "Separate dialogue and music", "studio"),
        action("Transcribe", "Speech to text", "transcribe"),
      ),
    ),
  );
}
