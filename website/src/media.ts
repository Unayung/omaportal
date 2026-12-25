// Set `youtubeId` (e.g. "dQw4w9WgXcQ") or `src` (hosted MP4 URL) to show the
// recorded demo video on the homepage instead of the interactive vector preview.
export const DEMO_VIDEO: {
  youtubeId?: string;
  src?: string;
  poster?: string;
  title: string;
  caption: string;
} = {
  title: "Omaportal — Mac apps on Linux and Wayland",
  caption:
    "Stream the full Mac desktop or individual apps like Messages tiled on Wayland, resize seamlessly, paste from Linux, and drag in screenshots.",
};

export interface ScreenshotItem {
  id: string;
  title: string;
  caption: string;
  src?: string;
  badge: string;
}

export const SCREENSHOTS: ScreenshotItem[] = [
  {
    id: "window-mirror",
    title: "Per-window Wayland mirrors",
    caption:
      "Messages, Xcode, or any macOS app runs as its own Wayland window with HiDPI scaling on Omaportal Stage, native cursor shapes, and per-app Opus audio.",
    badge: "QUIC · 60 fps",
  },
  {
    id: "remote-unlock",
    title: "Remote unlock & TCC clicks",
    caption:
      "Unlock a locked Mac from Linux over Apple Screen Sharing (SRP-6a + encrypted RFB) and click macOS TCC and Gatekeeper dialogs directly from Desktop mode.",
    badge: "SRP-6a · RFB",
  },
  {
    id: "launcher",
    title: "One launcher for every window",
    caption:
      "Search open windows, apps, computers and settings in one list that follows your Omarchy theme. See the selected window live, and pin apps to your app menu with Ctrl+P.",
    badge: "GPUI · Vulkan",
  },
];
