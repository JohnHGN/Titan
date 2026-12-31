import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { PillEvent } from "./types";

async function init(): Promise<void> {
  const container = document.getElementById("pill-container");
  const pill = document.getElementById("pill");
  const textEl = document.getElementById("pill-text");
  if (!container || !pill || !textEl) return;

  let hideTimer: number | null = null;

  await listen<PillEvent>("transcript-pill", (event) => {
    const { visible, text, kind } = event.payload;
    if (hideTimer !== null) {
      window.clearTimeout(hideTimer);
      hideTimer = null;
    }

    if (!visible || !text.trim()) {
      container.classList.add("hidden");
      hideTimer = window.setTimeout(() => {
        void invoke("update_pill_visibility", { visible: false });
      }, 150);
      return;
    }

    textEl.textContent = text;
    pill.className = `glass-pill kind-${kind}`;
    container.classList.remove("hidden");
    void invoke("update_pill_visibility", { visible: true });
  });
}

void init();
