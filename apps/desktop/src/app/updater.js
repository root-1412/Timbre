/**
 * In-app updater state machine.
 *
 * The manifest check is handled by the backend. This controller downloads the
 * verified artifact first, then installs it and restarts only on the next
 * explicit click. A running separation, transcription, or export blocks the
 * restart.
 */

export function isAppBusy(state) {
  return Boolean(
    (state?.activeJobs ?? 0) > 0 || state?.studio?.running || state?.transcribe?.running,
  );
}

export function createUpdater({ invoke, toast, getState = () => ({}), onChange = () => {} }) {
  let phase = "idle";
  let pending = null;
  let downloadedPath = null;

  function snapshot() {
    let label = "";
    if (phase === "downloading") label = "Downloading update…";
    else if (phase === "installing") label = "Installing update…";
    else if (phase === "ready") label = "Restart to update";
    else if (phase === "available" && pending) label = `Update ${pending.latest}`;
    else if (phase === "unavailable" && pending) {
      label = `Update ${pending.latest} unavailable for this platform`;
    }
    return {
      phase,
      current: pending?.current ?? null,
      latest: pending?.latest ?? null,
      notes: pending?.notes ?? "",
      asset: pending?.asset ?? null,
      downloaded: downloadedPath,
      label,
      disabled:
        phase === "downloading" || phase === "installing" || phase === "unavailable",
    };
  }

  function update() {
    onChange(snapshot());
  }

  async function check({ manual = false } = {}) {
    if (phase === "downloading" || phase === "installing") return;
    try {
      const result = await invoke("check_update", { manifestUrl: null });
      if (result.update_available && result.asset) {
        pending = result;
        downloadedPath = null;
        phase = "available";
        update();
        if (manual) toast(`Tafseel ${result.latest} is available.`, "info");
      } else if (result.update_available) {
        pending = result;
        downloadedPath = null;
        phase = "unavailable";
        update();
        if (manual) {
          toast(
            `Tafseel ${result.latest} is available, but there is no build for this platform.`,
            "info",
          );
        }
      } else {
        pending = null;
        downloadedPath = null;
        phase = "idle";
        update();
        if (manual) toast(`Tafseel ${result.current} is up to date.`, "success");
      }
    } catch (error) {
      if (manual) toast(String(error), "error");
    }
  }

  async function activate() {
    if (
      !pending ||
      phase === "downloading" ||
      phase === "installing" ||
      phase === "idle" ||
      phase === "unavailable"
    ) {
      return;
    }

    if (phase === "available") {
      phase = "downloading";
      update();
      try {
        const result = await invoke("download_update", {
          version: pending.latest,
          asset: pending.asset,
        });
        downloadedPath = result?.path ?? null;
        phase = "ready";
        update();
        toast("Update downloaded. Click again to restart and install.", "info");
      } catch (error) {
        phase = "available";
        update();
        toast(String(error), "error");
      }
      return;
    }

    if (isAppBusy(getState())) {
      toast("Finish the current job before restarting to update.", "error");
      return;
    }

    phase = "installing";
    update();
    try {
      const outcome = await invoke("install_update", {
        version: pending.latest,
        path: downloadedPath,
        asset: pending.asset,
      });
      toast(outcome?.message || "Update installed.", "success");
      if (outcome?.restart_required) {
        await invoke("restart_app");
      } else {
        phase = "idle";
        update();
      }
    } catch (error) {
      phase = "ready";
      update();
      toast(String(error), "error");
    }
  }

  return { snapshot, check, activate };
}
