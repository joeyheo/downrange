#!/usr/bin/env python3
"""Drive the browser console's setup flow in headless Chromium and save screenshots.

Not part of CI: it needs Playwright (`pip install playwright && playwright install chromium`).

    downranged web --addr 127.0.0.1:48722 --projects /tmp/downrange-projects &
    python3 scripts/web-smoke.py http://127.0.0.1:48722 some-log.csv out-dir [seconds-of-replay]

It uploads the CSV, checks the review page lists columns and templates, switches one suggested
limit on, creates the project, waits for the dashboard, and checks numbers are on screen.
Exit code 0 means every check passed. Screenshots land in out-dir either way.
"""
import asyncio
import os
import sys

from playwright.async_api import async_playwright

base, csv, out = sys.argv[1], sys.argv[2], sys.argv[3]
replay_s = float(sys.argv[4]) if len(sys.argv) > 4 else 8.0
failures = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        failures.append(what)


async def main():
    os.makedirs(out, exist_ok=True)
    async with async_playwright() as p:
        browser = await p.chromium.launch()
        page = await browser.new_page(viewport={"width": 1600, "height": 1000})
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        await page.goto(base)
        await page.wait_for_selector(".drop")
        await page.screenshot(path=f"{out}/1-choose.png")
        await page.set_input_files("input[type=file]", csv)
        await page.wait_for_selector("table.cols")
        rows = await page.locator("table.cols tr").count()
        check(rows > 2, f"review lists columns ({rows - 1})")
        cards = await page.locator(".card").count()
        check(cards == 7, f"seven page templates offered or greyed ({cards})")
        limits = page.locator("table.cols td label input[type=checkbox]")
        if await limits.count():
            await limits.first.check()
        await page.screenshot(path=f"{out}/2-review.png", full_page=True)
        await page.get_by_text("Create the project and open the dashboard").click()
        await page.wait_for_selector(".grid .w", timeout=20000)
        check(await page.locator("#tabs button").count() >= 1, "dashboard has page tabs")
        await page.wait_for_timeout(int(replay_s * 1000))
        big = await page.locator(".w .big").first.inner_text()
        check(any(ch.isdigit() for ch in big) or big.isupper(), f"a value is on screen ({big!r})")
        health = await page.locator("#health").inner_text()
        check(health.startswith("frames ") and not health.startswith("frames 0"), f"frames are arriving ({health[:24]!r})")
        await page.screenshot(path=f"{out}/3-overview.png")
        tabs = page.locator("#tabs button")
        for i in range(await tabs.count()):
            name = (await tabs.nth(i).inner_text()).strip()
            await tabs.nth(i).click()
            await page.wait_for_timeout(600)
            await page.screenshot(path=f"{out}/4-{name.lower().replace(' ', '-')}.png")
        # A phone-width window still shows the page.
        await page.set_viewport_size({"width": 420, "height": 900})
        await page.wait_for_timeout(700)
        await page.screenshot(path=f"{out}/5-narrow.png")
        check(not errors, f"no script errors {errors[:3] if errors else ''}")
        await browser.close()


asyncio.run(main())
sys.exit(1 if failures else 0)
