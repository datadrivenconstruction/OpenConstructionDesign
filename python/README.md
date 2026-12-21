# ocd: Python client for OpenConstructionDesign

Every command of the editor (the same registry the assistant and MCP agents use) as a typed
Python method, blocking or async. No native dependencies; pandas is optional.

```python
import ocd

c = ocd.connect()                       # running editor: DDC_MCP_PORT and DDC_MCP_TOKEN
# or, no window at all:
c = ocd.Client.serve("house.ddc", out="house_edited.ddc")

walls = c.dataframe("category=wall", ["name", "length"])
c.create_elements(title="Wall", cat="wall", items=[{"a": [0, 0], "b": [5, 0]}])
ocd.quantities_rows(c, group_by="type")
c.close()
```

Install from a checkout: `pip install ./python` (add `[pandas]` for DataFrames).
Full guide: `docs/python-api.md`. Examples and a notebook: `python/examples/`.
