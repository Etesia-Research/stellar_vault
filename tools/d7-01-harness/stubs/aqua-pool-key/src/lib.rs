#![no_std]
use soroban_sdk::{contract, contractimpl, xdr::ToXdr, Address, BytesN, Env, Vec};

#[contract]
pub struct AquaPoolKey;

#[contractimpl]
impl AquaPoolKey {
    /// sha256 of the XDR of the ScVal of the tuple (tokens, pool_index), as the vault's Aqua hop check computes it.
    pub fn key(env: Env, tokens: Vec<Address>, pool_index: BytesN<32>) -> BytesN<32> {
        env.crypto().sha256(&(tokens, pool_index).to_xdr(&env)).into()
    }
}
