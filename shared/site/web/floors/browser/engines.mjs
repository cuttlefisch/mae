// SPDX-License-Identifier: GPL-3.0-or-later
// The engines the WebGL suites run in: Chromium (WebGL through SwiftShader,
// no GPU needed) and Firefox. Paths from MAE_CHROMIUM and MAE_FIREFOX.

export const WEBGL_ENGINES = [
  {
    name: "chromium",
    launch: {
      executablePath: process.env.MAE_CHROMIUM ?? "/usr/bin/chromium-browser",
      headless: true,
      // WebGL without a GPU: SwiftShader
      args: [
        "--no-sandbox",
        "--disable-setuid-sandbox",
        "--use-angle=swiftshader",
        "--enable-unsafe-swiftshader",
      ],
    },
  },
  {
    name: "firefox",
    launch: {
      browser: "firefox",
      executablePath: process.env.MAE_FIREFOX ?? "/usr/bin/firefox",
      headless: true,
      args: ["-no-remote"],
    },
  },
];
