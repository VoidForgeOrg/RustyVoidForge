#!/usr/bin/env python3
"""Scenario 6 (i): a latency proxy, 127.0.0.1:LISTEN -> 127.0.0.1:TARGET (staging tool, not product code).

Every chunk from the server to the client is forwarded DELAY seconds after it arrived, in order,
so each round trip gets DELAY more latency and throughput is not capped. DELAY is read from the
file CONTROL (a number of seconds) on every chunk, so it can be changed while traffic flows.

    delayproxy.py LISTEN TARGET CONTROL      e.g. delayproxy.py 15432 5432 /path/delay
"""
import asyncio, sys, time

LISTEN, TARGET, CONTROL = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]


def delay() -> float:
    try:
        with open(CONTROL) as f:
            return max(0.0, float(f.read().strip() or 0))
    except (OSError, ValueError):
        return 0.0


async def plain(r, w):
    try:
        while data := await r.read(65536):
            w.write(data)
            await w.drain()
    except OSError:
        pass
    finally:
        w.close()


async def delayed(r, w):
    q: asyncio.Queue = asyncio.Queue()

    async def reader():
        try:
            while data := await r.read(65536):
                q.put_nowait((time.monotonic() + delay(), data))
        except OSError:
            pass
        q.put_nowait(None)

    async def writer():
        try:
            while (item := await q.get()) is not None:
                due, data = item
                await asyncio.sleep(max(0.0, due - time.monotonic()))
                w.write(data)
                await w.drain()
        except OSError:
            pass
        finally:
            w.close()

    await asyncio.gather(reader(), writer())


async def handle(cr, cw):
    try:
        sr, sw = await asyncio.open_connection("127.0.0.1", TARGET)
    except OSError:
        cw.close()
        return
    print(time.strftime("%H:%M:%S"), "conn", flush=True)
    await asyncio.gather(plain(cr, sw), delayed(sr, cw))


async def main():
    server = await asyncio.start_server(handle, "127.0.0.1", LISTEN)
    print(time.strftime("%H:%M:%S"), f"listening {LISTEN} -> {TARGET}", flush=True)
    async with server:
        await server.serve_forever()


asyncio.run(main())
