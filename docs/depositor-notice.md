# Notice to depositors

This notice is for everyone who holds shares of the Etesia vault, directly or through the DeFindex vault that uses the Etesia vault as its strategy.

## Audit underway

The external audit of the Etesia contracts is underway.

## Contract status

- The Etesia vault, its pricing contract and its DeFindex adapter are upgradable under an Etesia cold wallet. The lock is pending.
- Until the lock, Etesia can replace the strategy's code and change its configuration. After the lock, the code cannot change; only the fees, the roles and a resume after a pause can change, each announced on chain 34,560 ledgers before it applies.
- The DeFindex vault's Manager can replace that vault's code.
- After the audit, the DeFindex vault's upgradability ends in one of two ways. Its users are asked to move to a second DeFindex vault that is not upgradable. Or, if DeFindex vault code without an upgrade path is confirmed, the DeFindex vault is upgraded to it and nobody moves.

## Withdrawals

- Withdrawals are paid from a USDC buffer of about 5% of the vault. A withdrawal above what the vault can pay now (`max_withdraw`) is served once the keeper has freed USDC. Exits are served first come, first served. When a withdrawal is refused for this reason, the Builder can report it, signed by your wallet, and offers the withdrawal again once the keeper has served the report.
- The same applies to a DeFindex rescue. A rescue returns nothing until the strategy's whole balance is inside what the vault can pay, and then returns all of it.
- While a short is open, a withdrawal can also be paid from collateral the vault releases, inside its debt and health limits. No release is made while a liquidation auction is open on the vault, and no withdrawal passes while the lending pool's price is missing or too old. Both end by themselves or by the keeper's repayment.
- At the largest short, exits wait for the keeper.
- When the Blend pool leaves the vault's limits, the short is closed and the vault continues long-only.
- A redemption in kind (`redeem_in_kind`) works only once every Blend position of the vault is closed. The receiving account must be able to hold every asset it is paid.

## Prices

- The vault prices a deposit and an exit at the Reflector mark. Reflector publishes a price each 300 seconds, so the mark can be behind the market. An account that deposits before a mark rises, and exits after it, takes a part of the gain of the other holders. A holder that exits before a mark falls leaves a part of the loss to the holders that stay. Etesia accepts this risk with no contract change until the lock.
- While a mark is older than the vault's limit, the vault refuses deposits and withdrawals, and every DeFindex operation on the strategy stops. They pass again once a fresh mark arrives.

## The reserve asset

The vault holds USTRY. USTRY's issuer can freeze and claw back the vault's USTRY balance.
