(() => {
  const REPO = "joconh/OpenGrip";
  const API_URL = `https://api.github.com/repos/${REPO}/releases/latest`;
  const FALLBACK_URL = `https://github.com/${REPO}/releases/latest`;

  function detectOS() {
    const ua = navigator.userAgent || "";
    const platform = navigator.platform || "";
    if (/Mac|iPhone|iPad/i.test(platform) || /Macintosh/i.test(ua)) return "macos";
    if (/Win/i.test(platform) || /Windows/i.test(ua)) return "windows";
    if (/Linux|X11/i.test(platform) || /Linux/i.test(ua)) return "linux";
    return "macos";
  }

  // Install tabs
  const tabBtns = document.querySelectorAll(".tab-btn");
  const tabPanels = document.querySelectorAll(".tab-panel");
  function activateTab(os) {
    tabBtns.forEach((btn) => {
      const isActive = btn.dataset.tab === os;
      btn.classList.toggle("active", isActive);
      btn.setAttribute("aria-selected", String(isActive));
    });
    tabPanels.forEach((panel) => {
      panel.classList.toggle("active", panel.id === `tab-${os}`);
    });
  }
  tabBtns.forEach((btn) => {
    btn.addEventListener("click", () => activateTab(btn.dataset.tab));
  });

  const detectedOS = detectOS();
  activateTab(detectedOS);

  // Copy buttons
  document.querySelectorAll(".copy-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const target = document.getElementById(btn.dataset.copy);
      if (!target) return;
      try {
        await navigator.clipboard.writeText(target.textContent.trim());
        const prev = btn.textContent;
        btn.textContent = "Copied!";
        setTimeout(() => {
          btn.textContent = prev;
        }, 1600);
      } catch {
        // Clipboard permission denied; leave selectable text
      }
    });
  });

  // Wire direct GitHub Release asset URLs dynamically
  fetch(API_URL, { headers: { Accept: "application/vnd.github+json" } })
    .then((res) => (res.ok ? res.json() : null))
    .then((release) => {
      if (!release || !release.tag_name) return;
      const tag = release.tag_name;
      const assets = Array.isArray(release.assets) ? release.assets : [];

      const badge = document.getElementById("release-badge");
      if (badge) badge.textContent = `${tag} · Latest Release · MIT`;

      const dlVer = document.getElementById("download-version");
      if (dlVer) dlVer.textContent = tag;

      document.querySelectorAll("[data-asset]").forEach((link) => {
        const suffix = link.getAttribute("data-asset");
        const found = assets.find((a) => a.name && a.name.endsWith(suffix));
        if (found && found.browser_download_url) {
          link.href = found.browser_download_url;
        } else {
          link.href = release.html_url || FALLBACK_URL;
        }
      });

      const heroBtn = document.getElementById("hero-download-btn");
      const heroLabel = document.getElementById("hero-download-label");
      const preferredByOS = {
        macos: { suffix: "macos-universal.dmg", label: `Download for macOS (${tag})` },
        linux: { suffix: "linux-x86_64.AppImage", label: `Download for Linux (${tag})` },
        windows: { suffix: "windows-x86_64.msi", label: `Download for Windows (${tag})` },
      };
      const pref = preferredByOS[detectedOS] || preferredByOS.macos;
      const heroAsset = assets.find((a) => a.name && a.name.endsWith(pref.suffix));
      if (heroBtn && heroLabel) {
        heroLabel.textContent = pref.label;
        heroBtn.href = (heroAsset && heroAsset.browser_download_url) || release.html_url || FALLBACK_URL;
      }
    })
    .catch(() => {
      // Static fallback links to /releases/latest already work
    });
})();
