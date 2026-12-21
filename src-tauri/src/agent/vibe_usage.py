"""Read the Vibe Code monthly allowance, the same numbers Vibe's /usage view shows.

Run with the Python of the Vibe install (the interpreter next to the `vibe`
binary). Prints one JSON line on stdout:

  {"available": true, "usage_percentage": 6.2, "reset_at": "...", "plan": "...", "payg": false}
  {"available": false}            # signed out, no Mistral key, or no budget to show
  {"available": false, "error": "..."}  # unexpected failure, exit code 2

Exit code 0 means the read ran and the answer is authoritative (Hivemind shows
or clears the budget). Exit code 2 means the read failed (Vibe updated and moved
its internals, no network, ...): Hivemind keeps its last reading.

The imports are Vibe-internal and may move between Vibe versions; every failure
is caught and reported as JSON rather than a traceback.
"""

import asyncio
import json
import sys


async def read() -> dict:
    from vibe.core.config.harness_files._harness_manager import (
        init_harness_files_manager,
    )
    from vibe.core.config.default_orchestrator import build_user_config_orchestrator
    from vibe.core.platform_auth._mistral import mistral_credentials
    from vibe.app_server._billing import HttpBillingGateway

    init_harness_files_manager("user")
    orchestrator = await build_user_config_orchestrator()
    mistral = mistral_credentials(orchestrator.config)
    if mistral is None:
        return {"available": False}
    read = await HttpBillingGateway().read(
        api_base=mistral.provider.api_base,
        credentials=mistral.credentials,
        with_budget=True,
    )
    out = {"available": False}
    if read.subscription is not None:
        out["plan"] = read.subscription.plan_name
        out["payg"] = bool(read.subscription.vibe_payg_enabled)
    detail = read.budget.vibe_budget if read.budget else None
    if detail is not None and detail.initial_budget > 0:
        out.update(
            available=True,
            usage_percentage=max(0.0, detail.usage_percentage),
            reset_at=detail.reset_at,
            payg=bool(detail.payg_enabled or out.get("payg")),
        )
    return out


def main() -> int:
    try:
        result = asyncio.run(read())
    except Exception as exc:
        print(json.dumps({"available": False, "error": f"{type(exc).__name__}: {exc}"}))
        return 2
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())
