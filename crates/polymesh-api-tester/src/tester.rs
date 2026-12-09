use std::collections::HashMap;

#[cfg(feature = "no_sudo")]
use polymesh_api::client::MultiSignature;
#[cfg(feature = "no_sudo")]
use sp_runtime::codec::Encode;

use polymesh_api::{
  client::{AccountId, AssetId, IdentityId},
  polymesh::types::polymesh_primitives::{
    secondary_key::{ExtrinsicPermissions, KeyRecord, Permissions, SecondaryKey},
    subset::SubsetRestriction,
    ticker::Ticker,
  },
  Api,
};
#[cfg(feature = "no_sudo")]
use polymesh_api::{
  client::{BytesPayload, Encoded, Signer},
  polymesh::types::{polymesh_primitives::identity::SecondaryKeyWithAuth, primitive_types::H512},
};
use polymesh_api_client_extras::*;

use crate::*;

#[cfg(not(feature = "no_sudo"))]
async fn get_sudo_signer(api: &Api, signer: &DbAccountSigner) -> Option<DbAccountSigner> {
  api.query().sudo().key().await.ok()?.and_then(|key| {
    if key == signer.account() {
      Some(signer.clone())
    } else {
      None
    }
  })
}

#[cfg(feature = "no_sudo")]
async fn get_sudo_signer(_api: &Api, _signer: &DbAccountSigner) -> Option<DbAccountSigner> {
  None
}

pub struct PolymeshTester {
  pub api: Api,
  seed: String,
  init_polyx: u128,
  db: Db,
  pub cdd: DbAccountSigner,
  pub sudo: Option<DbAccountSigner>,
  users: HashMap<String, User>,
}

impl PolymeshTester {
  pub async fn new() -> Result<Self> {
    let api = client_api().await?;
    // Generate a seed based on current timestamp.
    // We use a 'seed' to allow running tests in parallel.
    let ts = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .expect("now later then epoch")
      .as_nanos();
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| "accounts.db".into());
    let db = Db::open(api.clone(), &url).await?;
    let cdd = DbAccountSigner::alice(db.clone());
    let sudo = get_sudo_signer(&api, &cdd).await;
    Ok(Self {
      api,
      init_polyx: 10_000 * ONE_POLYX,
      seed: format!("{}", ts),
      cdd,
      sudo,
      users: Default::default(),
      db,
    })
  }

  /// Set how much POLYX to fund each user.
  pub fn set_init_polyx(&mut self, val: u128) {
    self.init_polyx = val * ONE_POLYX;
  }

  pub fn has_sudo(&self) -> bool {
    self.sudo.is_some()
  }

  pub fn get_seed(&self) -> &str {
    &self.seed
  }

  pub fn dev_user(&self, name: &str) -> Result<DbAccountSigner> {
    DbAccountSigner::from_string(self.db.clone(), &format!("//{}", name))
  }

  fn set_user_did(&mut self, name: &str, did: IdentityId) {
    if let Some(user) = self.users.get_mut(name) {
      user.did = Some(did);
    }
  }

  fn update_user(&mut self, name: &str, user: &User) {
    self.users.insert(name.to_string(), user.clone());
  }

  pub fn new_signer_idx(&self, name: &str, idx: usize) -> Result<AccountSigner> {
    AccountSigner::from_string(&format!("//{}_{}_{}", self.seed, name, idx))
  }

  fn get_user(&mut self, name: &str) -> Result<User> {
    use std::collections::hash_map::Entry;
    match self.users.entry(name.to_string()) {
      Entry::Occupied(entry) => Ok(entry.get().clone()),
      Entry::Vacant(entry) => {
        let signer = AccountSigner::from_string(&format!("//{}_{}", self.seed, entry.key()))?;
        let user = User::new(&self.api, signer);
        Ok(entry.insert(user).clone())
      }
    }
  }

  /// Like `get_user`, but the primary key is a post-quantum (ML-DSA-65) key.
  fn get_pq_user(&mut self, name: &str) -> Result<User> {
    use std::collections::hash_map::Entry;
    match self.users.entry(format!("pq:{name}")) {
      Entry::Occupied(entry) => Ok(entry.get().clone()),
      Entry::Vacant(entry) => {
        let signer = AccountSigner::from_string_ml_dsa65(&format!("//{}_{}", self.seed, name))?;
        let user = User::new(&self.api, signer);
        Ok(entry.insert(user).clone())
      }
    }
  }

  /// Get the user if they exist, or create a new one, with a post-quantum
  /// (ML-DSA-65) primary key.  Make sure the user has an identity.
  ///
  /// The identity is created and funded by the CDD provider, so no on-chain
  /// (off-chain authorization) signature from the post-quantum key is needed.
  /// Proof of concept.
  pub async fn pq_user(&mut self, name: &str) -> Result<User> {
    let mut user = self.get_pq_user(name)?;
    if user.did.is_none() {
      let account = user.account();
      let did = match self.get_did(account).await? {
        Some(did) => did,
        None => {
          #[cfg(feature = "no_sudo")]
          {
            self.register_user_without_sudo(&mut user).await?
          }
          #[cfg(not(feature = "no_sudo"))]
          {
            self.register_and_fund(account).await?
          }
        }
      };
      user.did = Some(did);
      self.users.insert(format!("pq:{name}"), user.clone());
    }
    Ok(user)
  }

  /// Get the user if they exist, or create a new one.  Make sure the user
  /// has an identity.
  pub async fn user(&mut self, name: &str) -> Result<User> {
    let mut user = self.get_user(name)?;
    if user.did.is_none() {
      #[cfg(feature = "no_sudo")]
      let did = self.register_user_without_sudo(&mut user).await?;
      #[cfg(not(feature = "no_sudo"))]
      let did = self.register_and_fund(user.account()).await?;
      user.did = Some(did);
      self.set_user_did(name, did);
    }
    Ok(user)
  }

  async fn load_dids(&mut self, users: &mut [User]) -> Result<()> {
    for user in users {
      // Skip users that have an identity.
      if user.did.is_some() {
        continue;
      }
      // Try getting the user's identity from the chain.
      user.did = self.get_did(user.account()).await?;
    }
    Ok(())
  }

  /// Get the users if they exist, or create them.  Make sure the users
  /// have identities.
  pub async fn users(&mut self, names: &[&str]) -> Result<Vec<User>> {
    let names = names.iter().map(|name| (*name, 0)).collect::<Vec<_>>();
    self.users_with_secondary_keys(names.as_slice()).await
  }

  /// Get the users if they exist, or create them.  Make sure the users
  /// have identities.
  pub async fn users_with_secondary_keys(&mut self, names: &[(&str, usize)]) -> Result<Vec<User>> {
    #[cfg(feature = "no_sudo")]
    {
      self.users_with_secondary_keys_without_sudo(names).await
    }
    #[cfg(not(feature = "no_sudo"))]
    {
      self.users_with_secondary_keys_with_sudo(names).await
    }
  }

  #[cfg(not(feature = "no_sudo"))]
  async fn users_with_secondary_keys_with_sudo(
    &mut self,
    names: &[(&str, usize)],
  ) -> Result<Vec<User>> {
    let mut users = Vec::new();
    let mut accounts = Vec::new();
    for (name, sk) in names {
      // Get or create user.
      let mut user = self.get_user(name)?;
      if user.secondary_keys.len() < *sk {
        for idx in 0..*sk {
          let sk = self.new_signer_idx(name, idx)?;
          accounts.push(sk.account());
          user.secondary_keys.push(sk);
        }
        self.update_user(name, &user);
      }
      accounts.push(user.account());
      users.push(user);
    }
    self.load_dids(users.as_mut_slice()).await?;
    // Calls for registering users and funding them.
    let mut calls = Vec::new();
    let has_sudo = self.has_sudo();
    // Add calls to register users missing identities.
    let mut need_dids = Vec::new();
    let mut has_secondary_keys = false;
    for (idx, user) in users.iter().enumerate() {
      if user.did.is_some() {
        continue;
      }
      need_dids.push(idx);
      if user.secondary_keys.len() > 0 {
        has_secondary_keys = true;
      }
      let secondary_keys = user
        .secondary_keys
        .iter()
        .map(|key| SecondaryKey {
          key: key.account(),
          permissions: Permissions {
            asset: SubsetRestriction::Whole,
            extrinsic: ExtrinsicPermissions::Whole,
            portfolio: SubsetRestriction::Whole,
          },
        })
        .collect();
      // User needs an identity.
      calls.push(
        self
          .api
          .call()
          .identity()
          .cdd_register_did_with_cdd(user.account(), secondary_keys, None)?
          .into(),
      );
    }
    // Add calls to fund the users.
    let mut sudos = Vec::new();
    for account in accounts {
      if has_sudo {
        // We have sudo, just set their balance.
        #[cfg(not(feature = "polymesh_v8"))]
        sudos.push(
          self
            .api
            .call()
            .balances()
            .set_balance(account.into(), self.init_polyx, 0)?
            .into(),
        );
        #[cfg(feature = "polymesh_v8")]
        sudos.push(
          self
            .api
            .call()
            .balances()
            .force_set_balance(account.into(), self.init_polyx)?
            .into(),
        );
      } else {
        // Transfer some funds to the user.
        calls.push(
          self
            .api
            .call()
            .balances()
            .transfer_with_memo(account.into(), self.init_polyx, None)?
            .into(),
        );
      }
    }
    let signer = self.sudo.as_mut().unwrap_or_else(|| &mut self.cdd);
    // Execute batch.  `force_batch` is used (instead of `batch`) so that if one call fails
    // (e.g. another test concurrently onboarding the same account), the rest of the calls
    // still execute and we get a per-item `ItemCompleted`/`ItemFailed` event to align results.
    let mut res = self
      .api
      .call()
      .utility()
      .force_batch(calls)?
      .submit_and_watch(signer)
      .await?;
    let sudo_res = if sudos.len() > 0 {
      Some(
        self
          .api
          .call()
          .sudo()
          .sudo(self.api.call().utility().batch(sudos)?.into())?
          .submit_and_watch(signer)
          .await?,
      )
    } else {
      None
    };
    let mut auths = HashMap::new();
    if has_secondary_keys {
      if let Some(events) = res.events().await? {
        for rec in &events.0 {
          match &rec.event {
            RuntimeEvent::Identity(IdentityEvent::AuthorizationAdded(
              _,
              _,
              Some(sk),
              auth,
              _,
              _,
            )) => {
              auths.insert(*sk, *auth);
            }
            _ => (),
          }
        }
      }
    }
    // Get new identities from batch events.  Each entry is aligned with the corresponding
    // call in `need_dids`, since `force_batch` emits one `ItemCompleted`/`ItemFailed` event
    // per call, in order.
    let ids = get_batch_created_ids(&mut res).await?;
    let mut joins = Vec::new();
    for idx in need_dids {
      let (name, _) = names[idx];
      let did = match ids.get(idx) {
        Some(BatchItemResult::Success(created)) => created.iter().find_map(|id| match id {
          CreatedIds::IdentityCreated(did) => Some(*did),
          id => {
            log::warn!("Unexpected id: {id:?}");
            None
          }
        }),
        Some(BatchItemResult::Failed(err)) => {
          // Most likely another test running in parallel already onboarded this account.
          log::warn!("cdd_register_did_with_cdd failed for {name}: {err:?}");
          None
        }
        None => None,
      };
      // If our registration call didn't produce a did (failed or missing), the account
      // might already have been onboarded by another test.  Check the chain directly.
      let did = match did {
        Some(did) => Some(did),
        None => self.get_did(users[idx].account()).await?,
      };
      let did = match did {
        Some(did) => did,
        None => {
          log::error!("Failed to get/create did for {name}");
          continue;
        }
      };
      let user = &mut users[idx];
      user.did = Some(did);
      for sk in &mut user.secondary_keys {
        if let Some(auth) = auths.remove(&sk.account()) {
          joins.push((auth, sk.clone()));
        }
      }
      self.set_user_did(name, did);
    }
    // Wait for both batches to finalize.
    if let Some(mut res) = sudo_res {
      res.wait_finalized().await?;
    }
    res.wait_finalized().await?;

    // Join Secondary keys to their identity.
    if joins.len() > 0 {
      let mut results = Vec::new();
      for (auth, mut sk) in joins {
        results.push(
          self
            .api
            .call()
            .identity()
            .join_identity_as_key(auth)?
            .submit_and_watch(&mut sk)
            .await?,
        );
      }
      // Wait for joins to execute.
      for mut res in results {
        res.ok().await?;
      }
    }
    Ok(users)
  }

  #[cfg(feature = "no_sudo")]
  async fn users_with_secondary_keys_without_sudo(
    &mut self,
    names: &[(&str, usize)],
  ) -> Result<Vec<User>> {
    let mut users = Vec::new();
    for (name, sk) in names {
      let mut user = self.get_user(name)?;
      if user.secondary_keys.len() < *sk {
        for idx in 0..*sk {
          let sk = self.new_signer_idx(name, idx)?;
          user.secondary_keys.push(sk);
        }
        self.update_user(name, &user);
      }
      users.push(user);
    }
    self.load_dids(users.as_mut_slice()).await?;
    for (idx, user) in users.iter_mut().enumerate() {
      let name = names[idx].0;
      let did = match user.did {
        Some(did) => {
          // Existing user: make sure it is funded and has its secondary keys.
          let init_polyx = self.init_polyx;
          self.fund_from_cdd(user.account(), init_polyx).await?;
          self.add_secondary_keys_without_sudo(user, did).await?;
          let init_polyx = self.init_polyx;
          self.fund_secondary_keys_from_cdd(user, init_polyx).await?;
          did
        }
        None => self.register_user_without_sudo(user).await?,
      };
      user.did = Some(did);
      self.set_user_did(name, did);
    }
    Ok(users)
  }

  #[cfg(feature = "no_sudo")]
  async fn register_user_without_sudo(&mut self, user: &mut User) -> Result<IdentityId> {
    let account = user.account();
    let init_polyx = self.init_polyx;
    // The account may have been registered concurrently.
    if let Some(did) = self.get_did(account.clone()).await? {
      user.did = Some(did);
      self.fund_from_cdd(account, init_polyx).await?;
      self.add_secondary_keys_without_sudo(user, did).await?;
      self.fund_secondary_keys_from_cdd(user, init_polyx).await?;
      return Ok(did);
    }
    // Fund the account just enough to pay for self-registration.  On Testnet,
    // `self_register_did` also gives the new identity its initial POLYX, so
    // the top-up below is usually a no-op there.
    eprintln!("[tester] self-register {account:?}: funding onboarding balance");
    let onboarding_amount = ONBOARDING_POLYX.max(MIN_SELF_REGISTER_POLYX);
    self
      .fund_from_cdd(account.clone(), onboarding_amount)
      .await?;
    // Make sure the funding is visible before submitting the self-register call.
    // The call needs enough balance to pay its fee.
    let balance = self.get_account_balance(account.clone()).await?;
    if balance < MIN_SELF_REGISTER_POLYX {
      return Err(polymesh_api::client::Error::ExtrinsicError(format!(
        "Account {account:?} has only {balance} POLYX; need at least {MIN_SELF_REGISTER_POLYX} for self-register"
      ))
      .into());
    }
    eprintln!("[tester] self-register {account:?}: funded balance={balance}, submitting");
    let mut res = self
      .api
      .call()
      .identity()
      .self_register_did()?
      .submit_and_watch(&mut user.primary_key)
      .await?;
    eprintln!(
      "[tester] self-register {account:?}: submitted hash={:?}",
      res.hash()
    );
    let did = match get_identity_id(&mut res).await? {
      Some(did) => {
        res.ok().await?;
        if res.wait_finalized().await?.is_none() {
          return Err(
            polymesh_api::client::Error::ExtrinsicError(format!(
              "Self-register transaction {:?} was not finalized",
              res.hash()
            ))
            .into(),
          );
        }
        did
      }
      None => {
        // If another process registered the account concurrently, use that DID.
        if let Some(did) = self.get_did(account.clone()).await? {
          did
        } else {
          eprintln!(
            "[tester] self-register {account:?}: not included status={:?} hash={:?}",
            res.status(),
            res.hash()
          );
          res.ok().await?;
          return Err(
            polymesh_api::client::Error::ExtrinsicError(format!(
              "Failed to self-register DID for {account:?}"
            ))
            .into(),
          );
        }
      }
    };
    user.did = Some(did);
    eprintln!("[tester] self-register {account:?}: registered, checking initial balance");
    // `self_register_did` gives Testnet identities their initial POLYX; top up
    // when connected to a chain where it doesn't.
    self.fund_from_cdd(account, init_polyx).await?;
    eprintln!("[tester] self-register {account:?}: initial balance ok");
    self.add_secondary_keys_without_sudo(user, did).await?;
    self.fund_secondary_keys_from_cdd(user, init_polyx).await?;
    Ok(did)
  }

  #[cfg(feature = "no_sudo")]
  async fn add_secondary_keys_without_sudo(
    &mut self,
    user: &mut User,
    did: IdentityId,
  ) -> Result<()> {
    if user.secondary_keys.is_empty() {
      return Ok(());
    }
    let now = self.api.query().timestamp().now().await?;
    let expires_at = now + 3_600_000;
    let nonce = self
      .api
      .query()
      .identity()
      .off_chain_authorization_nonce(did)
      .await?;
    let auth = ChainScopedMessage::new(
      &self.api,
      nonce,
      IDENTITY_ADD_SECONDARY_KEY_LABEL,
      Some(expires_at),
      did,
    )
    .await?;
    let payload = BytesPayload(Encoded::from(&auth)).encode();
    let mut keys: Vec<SecondaryKeyWithAuth<AccountId>> = Vec::new();
    for sk in &user.secondary_keys {
      match sk.sign(&payload).await? {
        MultiSignature::Sr25519(sig) => keys.push(SecondaryKeyWithAuth {
          secondary_key: SecondaryKey {
            key: sk.account(),
            permissions: Permissions {
              asset: SubsetRestriction::Whole,
              extrinsic: ExtrinsicPermissions::Whole,
              portfolio: SubsetRestriction::Whole,
            },
          },
          auth_signature: H512(sig.0),
        }),
        _ => {
          return Err(
            polymesh_api::client::Error::ExtrinsicError(
              "Only Sr25519 secondary keys are supported without sudo".into(),
            )
            .into(),
          )
        }
      }
    }
    // Skip keys that are already linked (e.g. from a previous run).
    let mut unlinked = Vec::new();
    for key in keys {
      if self.get_did(key.secondary_key.key.clone()).await?.is_none() {
        unlinked.push(key);
      }
    }
    if unlinked.is_empty() {
      return Ok(());
    }
    let mut res = self
      .api
      .call()
      .identity()
      .add_secondary_keys_with_authorization(unlinked, expires_at)?
      .submit_and_watch(&mut user.primary_key)
      .await?;
    res.ok().await?;
    if res.wait_finalized().await?.is_none() {
      return Err(
        polymesh_api::client::Error::ExtrinsicError(format!(
          "Add secondary keys transaction {:?} was not finalized",
          res.hash()
        ))
        .into(),
      );
    }
    Ok(())
  }

  #[cfg(feature = "no_sudo")]
  async fn fund_from_cdd(&mut self, account: AccountId, target: u128) -> Result<()> {
    self.fund_accounts_from_cdd(&[account], target).await
  }

  #[cfg(feature = "no_sudo")]
  async fn fund_secondary_keys_from_cdd(&mut self, user: &User, target: u128) -> Result<()> {
    let accounts = user
      .secondary_keys
      .iter()
      .map(|sk| sk.account())
      .collect::<Vec<_>>();
    self.fund_accounts_from_cdd(&accounts, target).await
  }

  #[cfg(feature = "no_sudo")]
  async fn fund_accounts_from_cdd(&mut self, accounts: &[AccountId], target: u128) -> Result<()> {
    let mut calls: Vec<polymesh_api::polymesh::types::runtime::RuntimeCall> = Vec::new();
    for account in accounts {
      let balance = self.get_account_balance(account.clone()).await?;
      if balance < target {
        calls.push(
          self
            .api
            .call()
            .balances()
            .transfer_with_memo(account.clone().into(), target - balance, None)?
            .into(),
        );
      }
    }
    if calls.is_empty() {
      return Ok(());
    }
    let mut res = self
      .api
      .call()
      .utility()
      .force_batch(calls)?
      .submit_and_watch(&mut self.cdd)
      .await?;
    res.ok().await?;
    if res.wait_finalized().await?.is_none() {
      return Err(
        polymesh_api::client::Error::ExtrinsicError(format!(
          "Funding transaction {:?} was not finalized",
          res.hash()
        ))
        .into(),
      );
    }
    Ok(())
  }

  #[cfg(feature = "no_sudo")]
  async fn get_account_balance(&self, account: AccountId) -> Result<u128> {
    let info = self.api.query().system().account(account).await?;
    Ok(info.data.free)
  }

  pub async fn key_records(&self, account: AccountId) -> Result<Option<KeyRecord<AccountId>>> {
    Ok(self.api.query().identity().key_records(account).await?)
  }

  pub async fn get_did(&self, account: AccountId) -> Result<Option<IdentityId>> {
    let did = match self.key_records(account).await? {
      Some(KeyRecord::PrimaryKey(did)) => Some(did),
      Some(KeyRecord::SecondaryKey(did)) => Some(did),
      _ => None,
    };
    Ok(did)
  }

  pub async fn register_and_fund(&mut self, account: AccountId) -> Result<IdentityId> {
    let did = match self.get_did(account).await? {
      Some(did) => did,
      None => {
        // `account` is not linked to an identity.
        // Create a new identity with `account` as the primary key.
        // `force_batch` is used so that if another test concurrently registers the same
        // account, the `transfer_with_memo` call still executes.
        let mut res = self
          .api
          .call()
          .utility()
          .force_batch(vec![
            self
              .api
              .call()
              .identity()
              .cdd_register_did_with_cdd(account, vec![], None)?
              .into(),
            self
              .api
              .call()
              .balances()
              .transfer_with_memo(account.into(), self.init_polyx, None)?
              .into(),
          ])?
          .execute(&mut self.cdd)
          .await?;
        match get_identity_id(&mut res).await? {
          Some(did) => did,
          None => {
            // `cdd_register_did_with_cdd` likely failed because another test running in
            // parallel already registered this account.  Query the chain directly.
            self.get_did(account).await?.ok_or_else(|| {
              Error::PolymeshApiClient(polymesh_api::client::Error::ExtrinsicError(format!(
                "Failed to get/create did for {account:?}"
              )))
            })?
          }
        }
      }
    };
    Ok(did)
  }

  pub fn gen_ticker(&self) -> Ticker {
    use rand::{thread_rng, Rng};
    let mut data = [0u8; 6];
    thread_rng().fill(&mut data[..]);
    let name = hex::encode_upper(data);
    Ticker(name.as_bytes().try_into().unwrap())
  }

  pub fn gen_asset_id(&self) -> AssetId {
    use rand::{thread_rng, Rng};
    let mut data = [0u8; 8];
    thread_rng().fill(&mut data[..]);
    let fake_name = hex::encode_upper(data);
    AssetId(fake_name.as_bytes().try_into().unwrap())
  }
}
