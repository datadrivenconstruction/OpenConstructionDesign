# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Wait until the model after a reload has really loaded, then read the wall count once."""
import time


def wait_model_loaded(probe, timeout=60.0, stable=2.0, poll=0.25, clock=time.monotonic, sleep=time.sleep):
    """probe() -> (counts_dict_or_None, log_len[, draft_sent]). Loaded = the host has answered the
    draft read (when reported), the editor answers, and neither counts nor bridge log changed for `stable` s.
    Returns the settled counts; TimeoutError (with the last state) when that never happens."""
    t0 = clock(); last = None; since = t0; state = None
    while True:
        try:
            state = probe()
        except Exception as e:  # page still navigating / editor not mounted
            state = ("error", repr(e)[:120])
        ok = (isinstance(state, tuple) and state[0] != "error" and state[0] is not None
              and (len(state) < 3 or bool(state[2])))
        key = repr(state)
        now = clock()
        if not ok or key != last:
            last, since = key, now
        elif now - since >= stable:
            return state[0]
        if now - t0 > timeout:
            raise TimeoutError(f"model not loaded {timeout:.0f} s after reload; last state {state}")
        sleep(poll)
