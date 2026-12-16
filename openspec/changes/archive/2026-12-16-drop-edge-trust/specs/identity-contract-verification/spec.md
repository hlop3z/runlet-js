## REMOVED Requirements

### Requirement: Contract verification is opt-in and layered
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Enabling the sub-mode requires complete configuration
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Signature verification against rotating JWKS
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Registered-claim validation
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Contract version drift gate
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Fail closed on an enriched route
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Freshness bound — no caching past expiry
**Reason**: drop-edge-trust: the signed identity contract only fed trusted-identity mode, which is removed. Removes the JWKS fetch and JWS verification (reqwest, jsonwebtoken).
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.
