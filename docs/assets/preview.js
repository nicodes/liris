for (const figure of document.querySelectorAll(".alpine")) {
  const controls = figure.querySelector(".compare");
  const buttons = controls.querySelectorAll("button");
  const command = figure.querySelector(".alpine-caption code");
  controls.hidden = false;
  for (const button of buttons) {
    button.addEventListener("click", () => {
      for (const choice of buttons) {
        const active = choice === button;
        choice.setAttribute("aria-pressed", String(active));
        document.getElementById(choice.getAttribute("aria-controls")).hidden = !active;
      }
      command.textContent = button.dataset.command;
    });
  }
}

for (const play of document.querySelectorAll(".play-motion")) {
  const still = document.getElementById(play.getAttribute("aria-controls"));
  const poster = still.getAttribute("src");
  const label = play.textContent;
  play.hidden = false;
  play.addEventListener("click", () => {
    const playing = still.getAttribute("src") === poster;
    still.src = playing ? play.dataset.motion : poster;
    play.textContent = playing ? "Stop animation" : label;
  });
}
