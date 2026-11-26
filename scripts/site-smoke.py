#!/usr/bin/env python3
"""Drive the static browser version in headless Chromium. Not part of CI (needs Playwright).

    scripts/build-site.sh
    python3 -m http.server -d site-dist 8080 --bind 127.0.0.1 &
    python3 scripts/site-smoke.py http://127.0.0.1:8080 out-dir

Loads the page, takes the built-in sample through import, switches a limit on, plays, pauses,
seeks, and checks that the page made no request to any other host. Exit code 0: all passed.
"""
import asyncio
import os
import sys
from urllib.parse import urlparse

from playwright.async_api import async_playwright

base, out = sys.argv[1], sys.argv[2]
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
        errors, hosts = [], set()
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        page.on("request", lambda r: hosts.add(urlparse(r.url).netloc) if r.url.startswith("http") else None)
        await page.goto(base)
        await page.wait_for_selector(".drop")
        await page.screenshot(path=f"{out}/1-start.png")
        await page.get_by_text("Try a made-up hot-fire log").click()
        await page.wait_for_selector("table.cols", timeout=20000)
        check(await page.locator("table.cols tr").count() > 10, "the sample's columns are listed")
        await page.locator("table.cols td label input[type=checkbox]").nth(2).check()
        await page.get_by_text("Create the project and open the dashboard").click()
        await page.wait_for_selector(".grid .w", timeout=20000)
        check(await page.locator("#note a[download]").count() == 3, "three project files offered for download")
        speed = page.locator("#actions select")
        await speed.select_option("16")
        await page.wait_for_timeout(2500)
        clock = await page.locator(".clock").inner_text()
        check(float(clock.split("/")[0]) > 20, f"the file is playing at 16x ({clock})")
        await page.screenshot(path=f"{out}/2-playing.png")
        await page.get_by_role("button", name="Pause").click()
        a = await page.locator(".clock").inner_text()
        await page.wait_for_timeout(600)
        check(a == await page.locator(".clock").inner_text(), "pause holds the clock")
        check("paused" in await page.locator("#link").inner_text(), "the page says paused")
        await page.locator("input.seek").fill("30000000")
        await page.wait_for_timeout(300)
        clock = await page.locator(".clock").inner_text()
        check(clock.startswith("30.0"), f"seek jumps to 30 s ({clock})")
        # A suggested limit sits outside the file's own range, so it can't alarm on this file.
        # What shows it is on: the alarm list stops saying that no limits are set.
        alarms = await page.locator(".w", has_text="Alarms").inner_text()
        check("Nothing is out of limits" in alarms, "the limit that was ticked is active")
        tabs = page.locator("#tabs button")
        for i in range(await tabs.count()):
            name = (await tabs.nth(i).inner_text()).strip()
            await tabs.nth(i).click()
            await page.wait_for_timeout(400)
            await page.screenshot(path=f"{out}/3-{name.lower().replace(' ', '-')}.png")
        await page.locator("input.seek").fill("5000000")
        await page.wait_for_timeout(300)
        check((await page.locator(".clock").inner_text()).startswith("5.0"), "seek goes backwards too")
        await page.get_by_text("Import a file").click()
        await page.wait_for_selector(".drop")
        check(len(hosts) == 1, f"every request went to the page's own host ({sorted(hosts)})")
        check(not errors, f"no script errors {errors[:3] if errors else ''}")
        await browser.close()


asyncio.run(main())
sys.exit(1 if failures else 0)
