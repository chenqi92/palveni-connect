# palveni-connect (Python SDK)

Python client SDK for **Palveni Connect** — opens end-to-end encrypted QUIC tunnels (direct NAT traversal with relay fallback and optional Ed25519 node-lock device certificates) to services running on your home nodes, exposing them on a local loopback URL (`http://127.0.0.1:<port>`).

## Installation

```bash
pip install palveni-connect
```

## Quick Start

```python
import asyncio
from palveni_connect import FileKeychain, restore_client, sign_in


async def main() -> None:
    keychain = FileKeychain()
    client = restore_client("https://connect.palveni.com", keychain)

    if not client.session_token():
        await sign_in(client, "alice", "your-password", keychain=keychain)

    nodes = await client.nodes()
    for node in nodes:
        print(node.id, node.name, [s.id for s in node.services])

    if nodes and nodes[0].services:
        endpoint = await client.serve(nodes[0].id, nodes[0].services[0].id)
        await endpoint.warm_up()
        print("Local endpoint:", endpoint.base_url("http"))
        await endpoint.close()

    await client.close_tunnels()


asyncio.run(main())
```
