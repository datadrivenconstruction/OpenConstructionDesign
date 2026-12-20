# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Several reads awaited together against the running editor (DDC_MCP_PORT, DDC_MCP_TOKEN)."""
import asyncio

import ocd


async def main() -> None:
    async with ocd.AsyncClient() as c:
        ctx, levels, walls = await asyncio.gather(
            c.get_context(),
            c.list_levels(),
            c.query_elements(filter="category=wall", limit=50),
        )
        print(ctx)
        print(levels)
        print(walls.get("total"), "walls")


asyncio.run(main())
