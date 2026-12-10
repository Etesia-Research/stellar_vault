#![no_std]
// Mirrors DeFindexStrategyTrait and StrategyError from the vendored
// defindex-strategy-core; the parent-WASM tests check the interface.
#[soroban_sdk::contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum StrategyError {
    NotInitialized = 401,
    NegativeNotAllowed = 410,
    InvalidArgument = 411,
    InsufficientBalance = 412,
    UnderflowOverflow = 413,
    ArithmeticError = 414,
    DivisionByZero = 415,
    InvalidSharesMinted = 416,
    OnlyPositiveAmountAllowed = 417,
    NotAuthorized = 418,
    ProtocolAddressNotFound = 420,
    DeadlineExpired = 421,
    ExternalError = 422,
    SoroswapPairError = 423,
    AmountBelowMinDust = 451,
    UnderlyingAmountBelowMin = 452,
    BTokensAmountBelowMin = 453,
    InternalSwapError = 454,
    SupplyNotFound = 455,
}
pub trait DeFindexStrategyTrait {
    fn __constructor(env: Env, asset: Address, init_args: Vec<Val>);
    fn asset(env: Env) -> Result<Address, StrategyError>;
    fn deposit(env: Env, amount: i128, from: Address) -> Result<i128, StrategyError>;
    fn harvest(env: Env, from: Address, data: Option<Bytes>) -> Result<(), StrategyError>;
    fn balance(env: Env, from: Address) -> Result<i128, StrategyError>;
    fn withdraw(env: Env, amount: i128, from: Address, to: Address) -> Result<i128, StrategyError>;
}
#[soroban_sdk::contractclient(name = "VaultClient")]
pub trait VaultInterface {
    fn query_asset(e: Env) -> Address;
    fn balance(e: Env, id: Address) -> i128;
    fn convert_to_assets(e: Env, shares: i128) -> i128;
    fn deposit(e: Env, assets: i128, receiver: Address, from: Address, operator: Address) -> i128;
    fn withdraw(e: Env, assets: i128, receiver: Address, owner: Address, operator: Address)
        -> i128;
    fn executor(e: Env) -> Address;
    fn authority(e: Env) -> Address;
    fn locked(e: Env) -> bool;
}
use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl, contracttype, symbol_short,
    token::TokenClient,
    vec, Address, Bytes, BytesN, ContractExecutable, Env, IntoVal, String, Symbol, TryFromVal, Val,
    Vec,
};

#[contracttype]
#[derive(Clone)]
enum Key {
    Binding,
    Guard,
}
#[contracttype]
#[derive(Clone)]
struct Binding {
    asset: Address,
    vault: Address,
    parent: Option<Address>,
}
// The events of the vendored defindex-strategy-core (event.rs), with the topics (strategy name, event).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DepositEvent {
    pub amount: i128,
    pub from: Address,
}
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WithdrawEvent {
    pub amount: i128,
    pub from: Address,
}
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HarvestEvent {
    pub amount: i128,
    pub from: Address,
    pub price_per_share: i128,
}
#[contract]
pub struct Adapter;
fn binding(e: &Env) -> Binding {
    e.storage().instance().get(&Key::Binding).unwrap()
}
fn parent(b: &Binding) -> Result<&Address, StrategyError> {
    b.parent.as_ref().ok_or(StrategyError::NotInitialized)
}
fn publish(e: &Env, event: Symbol, data: impl IntoVal<Env, Val>) {
    #[allow(deprecated)]
    e.events()
        .publish((String::from_str(e, "Etesia"), event), data.into_val(e));
}
fn enter(e: &Env, from: &Address) -> Result<Binding, StrategyError> {
    let b = binding(e);
    if from != parent(&b)? || e.storage().instance().get(&Key::Guard).unwrap_or(false) {
        return Err(StrategyError::NotAuthorized);
    }
    from.require_auth();
    e.storage().instance().set(&Key::Guard, &true);
    e.storage().instance().extend_ttl(172_800, 518_400);
    Ok(b)
}
fn leave(e: &Env) {
    e.storage().instance().set(&Key::Guard, &false);
}
fn balance(e: &Env, b: &Binding) -> i128 {
    let vault = VaultClient::new(e, &b.vault);
    vault.convert_to_assets(&vault.balance(&e.current_contract_address()))
}

#[contractimpl]
impl DeFindexStrategyTrait for Adapter {
    fn __constructor(e: Env, asset: Address, init_args: Vec<Val>) {
        assert!(init_args.len() == 1, "expected vault");
        let vault = Address::try_from_val(&e, &init_args.get(0).unwrap()).unwrap();
        assert!(
            VaultClient::new(&e, &vault).query_asset() == asset,
            "underlying mismatch"
        );
        e.storage().instance().set(
            &Key::Binding,
            &Binding {
                asset,
                vault,
                parent: None,
            },
        );
        e.storage().instance().extend_ttl(172_800, 518_400);
    }
    fn asset(e: Env) -> Result<Address, StrategyError> {
        Ok(binding(&e).asset)
    }
    fn balance(e: Env, from: Address) -> Result<i128, StrategyError> {
        let b = binding(&e);
        if from != *parent(&b)? {
            return Err(StrategyError::NotAuthorized);
        }
        Ok(balance(&e, &b))
    }
    fn deposit(e: Env, amount: i128, from: Address) -> Result<i128, StrategyError> {
        if amount <= 0 {
            return Err(StrategyError::OnlyPositiveAmountAllowed);
        }
        let b = enter(&e, &from)?;
        let this = e.current_contract_address();
        TokenClient::new(&e, &b.asset).transfer(&from, &this, &amount);
        e.authorize_as_current_contract(vec![
            &e,
            InvokerContractAuthEntry::Contract(SubContractInvocation {
                context: ContractContext {
                    contract: b.asset.clone(),
                    fn_name: Symbol::new(&e, "transfer"),
                    args: (&this, &b.vault, amount).into_val(&e),
                },
                sub_invocations: vec![&e],
            }),
        ]);
        VaultClient::new(&e, &b.vault).deposit(&amount, &this, &this, &this);
        let result = balance(&e, &b);
        publish(&e, symbol_short!("deposit"), DepositEvent { amount, from });
        leave(&e);
        Ok(result)
    }
    fn withdraw(e: Env, amount: i128, from: Address, to: Address) -> Result<i128, StrategyError> {
        if amount <= 0 {
            return Err(StrategyError::OnlyPositiveAmountAllowed);
        }
        let b = enter(&e, &from)?;
        if to == e.current_contract_address() || to == b.vault {
            return Err(StrategyError::NotAuthorized);
        }
        let vault = VaultClient::new(&e, &b.vault);
        let this = e.current_contract_address();
        let before = TokenClient::new(&e, &b.asset).balance(&to);
        // The vault's refusal, a contract error, is `InsufficientBalance`; any other failure fails this call.
        match vault.try_withdraw(&amount, &to, &this, &this) {
            Ok(Ok(_)) => {}
            Err(Ok(err)) if err.is_type(soroban_sdk::xdr::ScErrorType::Contract) => {
                return Err(StrategyError::InsufficientBalance)
            }
            _ => panic!(),
        }
        if TokenClient::new(&e, &b.asset).balance(&to) - before != amount {
            return Err(StrategyError::ExternalError);
        }
        let result = balance(&e, &b);
        publish(
            &e,
            symbol_short!("withdraw"),
            WithdrawEvent { amount, from },
        );
        leave(&e);
        Ok(result)
    }
    fn harvest(e: Env, from: Address, data: Option<Bytes>) -> Result<(), StrategyError> {
        let b = binding(&e);
        parent(&b)?;
        if data.is_some() {
            return Err(StrategyError::InvalidArgument);
        }
        let vault = VaultClient::new(&e, &b.vault);
        if from != vault.executor() {
            return Err(StrategyError::NotAuthorized);
        }
        from.require_auth();
        e.storage().instance().extend_ttl(172_800, 518_400);
        // The USDC value of one whole share (10^12 units) with 12 decimals (revision specification, 12.3).
        let price_per_share = vault.convert_to_assets(&100_000_000_000_000_000);
        publish(
            &e,
            symbol_short!("harvest"),
            HarvestEvent {
                amount: 0,
                from,
                price_per_share,
            },
        );
        Ok(())
    }
}
#[contractimpl]
impl Adapter {
    pub fn bind(e: Env, parent: Address) -> Result<(), StrategyError> {
        let mut b = binding(&e);
        if b.parent.is_some() {
            return Err(StrategyError::NotAuthorized);
        }
        VaultClient::new(&e, &b.vault).authority().require_auth();
        b.parent = Some(parent.clone());
        e.storage().instance().set(&Key::Binding, &b);
        publish(&e, symbol_short!("bind"), parent);
        Ok(())
    }
    pub fn upgrade(e: Env, new_wasm_hash: BytesN<32>) -> Result<(), StrategyError> {
        let vault = VaultClient::new(&e, &binding(&e).vault);
        vault.authority().require_auth();
        if vault.locked() {
            return Err(StrategyError::NotAuthorized);
        }
        e.deployer()
            .update_current_contract(ContractExecutable::Wasm(new_wasm_hash.clone()));
        publish(&e, symbol_short!("upgrade"), new_wasm_hash);
        Ok(())
    }
    pub fn vault(e: Env) -> Address {
        binding(&e).vault
    }
    pub fn parent(e: Env) -> Result<Address, StrategyError> {
        parent(&binding(&e)).cloned()
    }
}

#[cfg(test)]
mod tests;
