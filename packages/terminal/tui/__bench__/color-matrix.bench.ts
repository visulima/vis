/* eslint-disable import/no-extraneous-dependencies */
import { describe, test } from "vitest";

import { applyColorMatrix, COLOR_BLINDNESS_SIMULATION, hexToRgb, rgbToHex, transformHexColor } from "../src/ink/color-matrix";

describe("Color Matrix Transforms", () => {
    test("applyColorMatrix (single RGB)", async ({ bench }) => {
        await bench("applyColorMatrix (single RGB)", () => {
            applyColorMatrix(255, 128, 64, COLOR_BLINDNESS_SIMULATION.protanopia);
        }).run();
    });

    test("applyColorMatrix (all 4 simulations)", async ({ bench }) => {
        await bench("applyColorMatrix (all 4 simulations)", () => {
            applyColorMatrix(255, 128, 64, COLOR_BLINDNESS_SIMULATION.protanopia);
            applyColorMatrix(255, 128, 64, COLOR_BLINDNESS_SIMULATION.deuteranopia);
            applyColorMatrix(255, 128, 64, COLOR_BLINDNESS_SIMULATION.tritanopia);
            applyColorMatrix(255, 128, 64, COLOR_BLINDNESS_SIMULATION.achromatopsia);
        }).run();
    });

    test("transformHexColor (hex → matrix → hex)", async ({ bench }) => {
        await bench("transformHexColor (hex → matrix → hex)", () => {
            transformHexColor("#ff8040", COLOR_BLINDNESS_SIMULATION.protanopia);
        }).run();
    });

    test("hexToRgb (6-digit)", async ({ bench }) => {
        await bench("hexToRgb (6-digit)", () => {
            hexToRgb("#ff8040");
        }).run();
    });

    test("hexToRgb (3-digit)", async ({ bench }) => {
        await bench("hexToRgb (3-digit)", () => {
            hexToRgb("#f80");
        }).run();
    });

    test("rgbToHex", async ({ bench }) => {
        await bench("rgbToHex", () => {
            rgbToHex(255, 128, 64);
        }).run();
    });

    test("transform 256 colors through protanopia", async ({ bench }) => {
        await bench("transform 256 colors through protanopia", () => {
            for (let i = 0; i < 256; i++) {
                applyColorMatrix(i, 255 - i, (i * 7) % 256, COLOR_BLINDNESS_SIMULATION.protanopia);
            }
        }).run();
    });
});
