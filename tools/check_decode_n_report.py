#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Browser acceptance checks for the live local dN visual report (Playwright)."""
import argparse
import asyncio
import json
from pathlib import Path

from playwright.async_api import async_playwright


async def check(base, output):
    output.mkdir(parents=True, exist_ok=True)
    errors, responses = [], []
    comparisons = 0
    async with async_playwright() as p:
        browser = await p.chromium.launch(headless=True)
        page = await browser.new_page(viewport={"width": 1440, "height": 1100}, device_scale_factor=1, reduced_motion="reduce")
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("response", lambda response: responses.append({"url": response.url, "status": response.status}) if response.status >= 400 else None)
        await page.goto(base, wait_until="networkidle")
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        for clip in ["4k-short", "phone", "4k-long"]:
            await page.locator(f"[data-clip='{clip}']").click()
            for mode in ["worst", "fixed"]:
                await page.locator(f"[data-mode='{mode}']").click()
                for n in range(9):
                    await page.locator(f"#level-buttons button:nth-child({n + 1})").click()
                    await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
                    correct = await page.evaluate("""([clip,mode,n]) => {
                        const d=REPORT_DATA.datasets.find(d=>d.id===clip), c=d[mode][String(n)];
                        const image=document.querySelector('#candidate-frame');
                        return image.getAttribute('src')===c.candidate && image.naturalWidth===d.width
                          && image.naturalHeight===d.height
                          && document.querySelector('#crop-decoded').getAttribute('src')===c.crops.decoded
                          && document.querySelector('#level-output').textContent===`dN=${n}`
                          && document.querySelector('#output-identity').textContent===`#${c.tick}`
                          && document.querySelector('#source-identity').textContent===`#${c.provenance.canonical_frame}`
                          && document.querySelector('#candidate-label').textContent.includes(`#${c.provenance.canonical_frame}`)
                          && document.querySelector('#viewer-status').textContent.includes('verified');
                    }""", [clip, mode, n])
                    assert correct, (clip, mode, n)
                    if n == 0:
                        assert await page.locator("#frame-psnr").inner_text() == "Exact"
                        assert await page.locator("#tile-peak").inner_text() == "0"
                    comparisons += 1
        await page.locator("[data-clip='4k-long']").click()
        await page.locator("[data-mode='worst']").click()
        await page.locator("#level-buttons button:nth-child(2)").click()
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        await page.evaluate("scrollTo(0,0)")
        await page.screenshot(path=str(output / "desktop.png"), full_page=True)
        await page.locator("#inspect-cliff").click()
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        assert "Output #121" in await page.locator("#selection-note").inner_text()
        assert await page.locator("#source-identity").inner_text() == "#120"
        assert "Different canonical moments" in await page.locator("#identity-explanation").inner_text()
        assert await page.locator("[data-mode='fixed']").get_attribute("aria-pressed") == "true"
        await page.screenshot(path=str(output / "cliff.png"), full_page=False)
        await page.locator("[data-layout='wipe']").click()
        await page.locator("#wipe").fill("70")
        assert await page.locator("#wipe-output").inner_text() == "70%"
        assert await page.locator("#wipe-view").is_visible()
        await page.screenshot(path=str(output / "wipe.png"), full_page=False)
        await page.locator("#mark-tile").uncheck()
        assert await page.locator("#viewer").evaluate("node=>node.classList.contains('no-mark')")
        await page.locator("#mark-tile").check()
        # Reload preserves clip, N, comparison mode and layout from the fragment.
        fragment = page.url.split("#", 1)[1]
        await page.reload(wait_until="networkidle")
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        assert page.url.endswith(fragment)
        assert await page.locator("#wipe-view").is_visible()
        overflow = {}
        for width in [1440, 768, 390, 320]:
            await page.set_viewport_size({"width": width, "height": 844})
            overflow[str(width)] = await page.evaluate("document.documentElement.scrollWidth > innerWidth")
            assert not overflow[str(width)], width
        await page.set_viewport_size({"width": 390, "height": 844})
        await page.locator("[data-clip='phone']").click()
        await page.locator("[data-layout='split']").click()
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        await page.evaluate("scrollTo(0,0)")
        await page.screenshot(path=str(output / "mobile.png"), full_page=True)
        # Gallery cards select their own worst case even from fixed-frame mode.
        await page.locator(".gallery-card[data-n='3']").click()
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        assert await page.locator("[data-mode='worst']").get_attribute("aria-pressed") == "true"
        assert await page.locator("#level-output").inner_text() == "dN=3"
        # Native slider remains keyboard accessible.
        await page.locator("#level").focus()
        await page.keyboard.press("ArrowRight")
        await page.wait_for_function("document.querySelector('#viewer').getAttribute('aria-busy') === 'false'")
        assert await page.locator("#level-output").inner_text() == "dN=4"
        assert not errors, errors
        assert not responses, responses
        await browser.close()
    result = dict(base=base, comparison_states=comparisons, horizontal_overflow=overflow,
                  javascript_errors=errors, failed_http_responses=responses,
                  wipe=True, marker_toggle=True, fragment_reload=True, gallery=True,
                  keyboard_slider=True, canonical_identity_labels=True, screenshots=["desktop.png", "mobile.png", "cliff.png", "wipe.png"])
    (output / "browser-checks.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default="http://127.0.0.1:8769/")
    parser.add_argument("--output", type=Path, default=Path("reports/decode-n/evidence"))
    args = parser.parse_args()
    asyncio.run(check(args.base, args.output))


if __name__ == "__main__":
    main()
