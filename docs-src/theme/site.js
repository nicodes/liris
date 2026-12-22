const outline = document.querySelector(".on-page nav");
const pageSections = Array.from(outline?.querySelectorAll('a[href^="#"]') ?? [], (link) => ({
  link,
  section: document.getElementById(link.hash.slice(1)),
})).filter(({ section }) => section);

if (pageSections.length) {
  const page = document.documentElement;
  const layout = outline.closest(".docs-layout");
  let current;
  let frame;

  function updateSection() {
    frame = undefined;
    const visible = pageSections.filter(({ link, section }) => !link.hidden && !section.hidden);
    const readingLine = (parseFloat(getComputedStyle(page).scrollPaddingTop) || 0) + 1;
    let selected = visible[0];
    if (window.scrollY > 0 && window.scrollY + page.clientHeight >= page.scrollHeight - 1) {
      selected = visible[visible.length - 1];
    } else {
      for (const entry of visible) {
        if (entry.section.getBoundingClientRect().top > readingLine) break;
        selected = entry;
      }
    }

    if (selected === current) return;
    current?.link.removeAttribute("aria-current");
    current = selected;
    if (!selected) return;
    selected.link.setAttribute("aria-current", "location");
    const panel = outline.closest(".on-page");
    const bounds = panel.getBoundingClientRect();
    const active = current.link.getBoundingClientRect();
    if (active.top < bounds.top || active.bottom > bounds.bottom) {
      panel.scrollTop += active.top - bounds.top - bounds.height / 2;
    }
  }

  function scheduleUpdate() {
    if (frame === undefined) frame = requestAnimationFrame(updateSection);
  }

  window.addEventListener("scroll", scheduleUpdate, { passive: true });
  window.addEventListener("resize", scheduleUpdate);
  window.addEventListener("pageshow", scheduleUpdate);
  layout.addEventListener("toggle", scheduleUpdate, true);
  layout.addEventListener("transitionend", scheduleUpdate);
  layout.addEventListener("filterchange", scheduleUpdate);
  updateSection();
}

if (navigator.clipboard) {
  const feedback = new WeakMap();
  const status = document.createElement("span");
  status.className = "copy-status";
  status.setAttribute("role", "status");
  document.body.append(status);

  for (const button of document.querySelectorAll("[data-copy]")) {
    button.hidden = false;
    button.addEventListener("click", async () => {
      const code = button.closest(".listing").querySelector("code");
      let state = "copied";
      try {
        await navigator.clipboard.writeText(code.textContent);
      } catch {
        state = "failed";
      }
      clearTimeout(feedback.get(button));
      button.dataset.copyState = state;
      status.textContent = state === "copied"
        ? "Copied to clipboard."
        : "Copy failed. Select the text to copy it manually.";
      feedback.set(button, setTimeout(() => {
        delete button.dataset.copyState;
        status.textContent = "";
      }, 1800));
    });
  }
}
