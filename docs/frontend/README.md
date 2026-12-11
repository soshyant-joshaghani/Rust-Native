# Frontend developer's documentation

Everything a client developer needs, and nothing else: they never have to read a Rust file.

| File | What it is | Written by |
|------|------------|------------|
| [api-contract.md](api-contract.md) | The envelope, the codes, authentication, throttling, readiness: what no endpoint list can say | hand |
| [api-endpoints.md](api-endpoints.md) | Every endpoint with its auth, response type and declared error codes, and the full code catalogue | `api types` |
| `frontend/web/src/lib/api/schema.ts` (once the Svelte site is installed) | One TypeScript type per request and response, the envelope, the `ResponseCode` union, the endpoint map | `api types` |

Regenerate the two generated files after **any** change to a route, a request or response struct, a status or an error
code (it takes under a minute and needs no database, Redis or free port):

```bat
__ctrl__\rust-native-ctrl.bat api types
```

and commit them with the change. A change that leaves this folder describing the old API is unfinished work: see
"Docs stay current" in [AGENTS.md](../../AGENTS.md).

The live, interactive version of the same specification is `/docs` (Swagger) and `/sdoc` (Scalar) when
`ENVIRONMENT=local` or `EXPOSE_API_DOCS=true`.
