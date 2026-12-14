//! Wallet presentation of an immutable ERC-7730 decode. Child bindings are
//! inferences even when the selected bytes match a wallet built-in.

use alloy::primitives::{Address, U256};
use erc7730::{
    Asset, Call, Failure, Field, Operation, TextBudget, Value, format,
    plan::{Formatter, NameSource},
};
use wallet_ops::{WalletConnectDecodedCallKind as Kind, sanitize_display_name};

use super::super::ReviewAddress;
use super::{
    EffectiveChainConfig, WalletConnectAmount, WalletConnectIntentContext, WalletConnectRisk,
    token_amount_on_chain, token_operation_risks,
};
use crate::assets::WalletIconSource;

mod view;

const CALLDATA_PAGE_BYTES: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root) struct Description {
    pub(in crate::root::walletconnect) intent: String,
    pub(in crate::root::walletconnect) fields: Vec<Row>,
    /// A container can lose its rows while its children remain inspectable.
    pub(in crate::root::walletconnect) field_failure: Option<Failure>,
    pub(in crate::root::walletconnect) children: Vec<InferredCall>,
    pub(in crate::root::walletconnect) partial: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root::walletconnect) struct Row {
    pub group: Option<String>,
    pub label: String,
    pub value: FieldValue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root::walletconnect) enum FieldValue {
    Text(String),
    Address(ReviewAddress),
    Amount {
        asset: Option<Asset>,
        icon: Option<WalletIconSource>,
        raw: String,
        display: String,
    },
    Child(usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root::walletconnect) struct InferredCall {
    pub call: Call,
    pub native_display: Option<String>,
    pub interpretation: Interpretation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root::walletconnect) enum Interpretation {
    BuiltIn {
        kind: Kind,
        token_amount: Option<Box<WalletConnectAmount>>,
        token_icon: Option<WalletIconSource>,
        /// A descriptor's inferred sender never establishes the ERC-20 caller.
        allowance_owner: Option<&'static str>,
        /// Qualified here, never promoted to direct authority in the footer.
        warnings: Vec<String>,
    },
    Community(Description),
    Opaque(Failure),
}

impl Interpretation {
    const fn is_partial(&self) -> bool {
        match self {
            Self::Opaque(_) => true,
            Self::Community(nested) => nested.partial,
            Self::BuiltIn { .. } => false,
        }
    }
}

pub(super) fn resolve(
    tree: &erc7730::Description,
    context: WalletConnectIntentContext<'_>,
    selected_account: Address,
) -> Option<Box<Description>> {
    let mut presentation = Presentation {
        context,
        selected_account,
        budget: TextBudget::default(),
    };
    presentation.budget.charge(view::SECTION_TEXT_BYTES).ok()?;
    let mut description = presentation.prepare(tree).ok()?;
    presentation
        .populate(
            tree,
            &mut description,
            Sender::Transaction(selected_account),
        )
        .ok()?;
    Some(Box::new(description))
}

#[derive(Clone, Copy)]
enum Sender {
    Transaction(Address),
    Inferred(Option<Address>),
}

struct Presentation<'a> {
    context: WalletConnectIntentContext<'a>,
    selected_account: Address,
    budget: TextBudget,
}

impl<'a> Presentation<'a> {
    fn chain(&self, id: u64) -> Option<&'a EffectiveChainConfig> {
        if id == self.context.chain.chain_id {
            Some(self.context.chain)
        } else {
            self.context.chains.get(id)
        }
    }

    // Reserve the entire call tree, including hidden calls and wallet warnings,
    // before any calldata-sized community value can exhaust the shared budget.
    fn prepare(&mut self, tree: &erc7730::Description) -> Result<Description, Failure> {
        self.budget
            .charge(tree.children.len() * view::CHILD_TEXT_BYTES)?;
        let intent = self.label(&tree.format.intent)?;
        for field in tree.fields.iter().filter(|field| field.visible) {
            self.budget
                .charge(field.item.label.len() + field.group.map_or(0, str::len))?;
        }
        let children = tree
            .children
            .iter()
            .map(|op| {
                let (native_display, interpretation) = self
                    .prepare_child(op)
                    .unwrap_or_else(|reason| (None, Interpretation::Opaque(reason)));
                // Even a matched child can become opaque during populate. Reserve
                // one hex page per disclosure before any large field is formatted.
                if !matches!(interpretation, Interpretation::BuiltIn { .. }) {
                    self.budget
                        .charge(2 + 2 * op.call.data.len().min(CALLDATA_PAGE_BYTES))?;
                }
                Ok(InferredCall {
                    call: op.call.clone(),
                    native_display,
                    interpretation,
                })
            })
            .collect::<Result<_, Failure>>()?;
        Ok(Description {
            intent,
            fields: Vec::new(),
            field_failure: None,
            children,
            partial: false,
        })
    }

    fn prepare_child(
        &mut self,
        op: &Operation,
    ) -> Result<(Option<String>, Interpretation), Failure> {
        let call = &op.call;
        let native_display = call
            .value
            .map(|raw| self.native(call.chain_id, raw))
            .transpose()?;
        // Respect traversal and text limits. Built-ins use no community fields,
        // so exhausting those fields cannot hide an already bound approval.
        let interpretation = match &op.description {
            Err(reason @ (Failure::Depth | Failure::Calls | Failure::Bytes | Failure::Text)) => {
                Interpretation::Opaque(*reason)
            }
            _ if let Some(built_in) = self.built_in(call)? => built_in,
            Ok(nested) => self
                .prepare(nested)
                .map_or_else(Interpretation::Opaque, Interpretation::Community),
            Err(reason) => Interpretation::Opaque(*reason),
        };
        Ok((native_display, interpretation))
    }

    fn populate(
        &mut self,
        tree: &erc7730::Description,
        description: &mut Description,
        sender: Sender,
    ) -> Result<(), Failure> {
        match self.rows(tree, sender) {
            Ok(rows) => description.fields = rows,
            Err(Failure::Text) if !description.children.is_empty() => {
                description.field_failure = Some(Failure::Text);
                description.partial = true;
            }
            Err(reason) => return Err(reason),
        }
        for (op, child) in tree.children.iter().zip(&mut description.children) {
            self.populate_child(op, child);
            description.partial |= child.interpretation.is_partial();
        }
        Ok(())
    }

    fn populate_child(&mut self, op: &Operation, child: &mut InferredCall) {
        if let (Ok(nested), Interpretation::Community(prepared)) =
            (&op.description, &mut child.interpretation)
            && let Err(reason) = self.populate(nested, prepared, Sender::Inferred(op.call.from))
        {
            child.interpretation = Interpretation::Opaque(reason);
        }
    }

    fn rows(&mut self, tree: &erc7730::Description, sender: Sender) -> Result<Vec<Row>, Failure> {
        // Labels were charged during preparation, including child references.
        let label = |text: &str| sanitize_display_name(text).ok_or(Failure::Binding);
        let mut fields = Vec::new();
        for field in tree.fields.iter().filter(|field| field.visible) {
            let row = Row {
                group: field.group.map(label).transpose()?,
                label: label(&field.item.label)?,
                value: self.value(field, sender)?,
            };
            // A swap path can be hidden and a symbol can name multiple contracts.
            // Unknown amounts already include the contract in their raw fallback.
            let contract = self.amount_contract(&row)?;
            fields.push(row);
            fields.extend(contract);
        }
        Ok(fields)
    }

    fn amount_contract(&mut self, row: &Row) -> Result<Option<Row>, Failure> {
        let FieldValue::Amount {
            asset: Some(asset), ..
        } = row.value
        else {
            return Ok(None);
        };
        let chain_id = asset.chain_id;
        let Some(token) = asset
            .address
            .filter(|token| self.context.token_registry.get(chain_id, token).is_some())
        else {
            return Ok(None);
        };
        Ok(Some(Row {
            group: row.group.clone(),
            label: self
                .budget
                .write(format_args!("Token · Chain {chain_id}"))?,
            value: self.address_value(ReviewAddress::full(token))?,
        }))
    }

    fn built_in(&mut self, call: &Call) -> Result<Option<Interpretation>, Failure> {
        let Some(target) = call.to else {
            return Ok(None);
        };
        let wrapped = self
            .chain(call.chain_id)
            .and_then(|chain| chain.wrapped_native_token);
        let kind = Kind::from_calldata(&call.data, call.value).for_target(call.to, wrapped);
        let token_amount = match kind {
            Kind::NativeTransfer | Kind::WrappedDeposit => None,
            Kind::WrappedWithdraw { amount }
            | Kind::Erc20Transfer { amount, .. }
            | Kind::Erc20TransferFrom { amount, .. }
            | Kind::Erc20Approve { amount, .. } => Some(amount),
            _ => return Ok(None),
        };
        let approval = matches!(kind, Kind::Erc20Approve { .. });
        let (token_amount, token_icon) = if let Some(raw) = token_amount {
            let (amount, icon) = self.token(call.chain_id, target, raw, approval)?;
            (Some(Box::new(amount)), icon)
        } else {
            (None, None)
        };
        let allowance_owner = approval.then_some("Allowance owner unknown");
        if let Some(label) = allowance_owner {
            self.budget.charge(label.len())?;
        }
        let warnings = self.warnings(&kind, call.value, token_amount.as_deref())?;
        Ok(Some(Interpretation::BuiltIn {
            kind,
            token_amount,
            token_icon,
            allowance_owner,
            warnings,
        }))
    }

    fn warnings(
        &mut self,
        kind: &Kind,
        value: Option<U256>,
        amount: Option<&WalletConnectAmount>,
    ) -> Result<Vec<String>, Failure> {
        let mut warnings = Vec::new();
        // Keep the selected account for transferFrom comparisons only. The
        // caller that would actually grant an approval is unknown.
        for risk in token_operation_risks(kind, None, self.selected_account) {
            let warning = match risk {
                WalletConnectRisk::UnlimitedAllowance { spender } => self.budget.write(format_args!(
                    "If executed, this approval could let {spender} withdraw the approving account's tokens without a fixed limit until revoked."
                ))?,
                WalletConnectRisk::ForeignTransferSource { source } => self.budget.write(format_args!(
                    "If executed, this transfer could spend tokens from another account ({source})."
                ))?,
                _ => continue,
            };
            warnings.push(warning);
        }
        if matches!(kind, Kind::Erc20Approve { .. })
            && matches!(
                amount,
                Some(
                    WalletConnectAmount::Unlimited {
                        unrecognised_contract: true,
                        ..
                    } | WalletConnectAmount::RawToken { .. }
                )
            )
        {
            warnings.push(self.budget.write(format_args!(
                "The contract is unrecognised. Its allowance semantics are unknown."
            ))?);
        }
        if matches!(
            kind,
            Kind::Erc20Approve { .. } | Kind::Erc20Transfer { .. } | Kind::Erc20TransferFrom { .. }
        ) && value.is_some_and(|v| !v.is_zero())
        {
            warnings.push(self.budget.write(format_args!(
                "If executed, this token call could also send the attached native value."
            ))?);
        }
        Ok(warnings)
    }

    fn value(&mut self, field: &Field, sender: Sender) -> Result<FieldValue, Failure> {
        if let Some(fallback) = &field.item.encrypted_fallback {
            return self.label(fallback).map(FieldValue::Text);
        }
        if let Some(child) = field.child {
            return Ok(FieldValue::Child(child));
        }
        match &field.item.formatter {
            Formatter::Amount | Formatter::TokenAmount(_) => self.amount(field),
            Formatter::AddressName {
                sources,
                sender_address,
                ..
            } if let Some(address) = field.value.address() => {
                self.address(address, sources, sender_address, sender)
            }
            Formatter::TokenTicker(_) if let Some((token, symbol)) = self.known_ticker(field) => {
                let mut value = ReviewAddress::full(token);
                value.badge = Some(symbol.to_owned());
                self.address_value(value)
            }
            Formatter::Raw | Formatter::Unspecified
                if let Value::Address(address) = field.value =>
            {
                self.address(address, &[], &[], sender)
            }
            _ => {
                let text = self.scalar(field)?;
                self.argument_text(text).map(FieldValue::Text)
            }
        }
    }

    // Make invisible characters and literal escape sequences distinguishable
    // in both the review and the clipboard. The scalar already paid for its UTF-8.
    fn argument_text(&mut self, text: String) -> Result<String, Failure> {
        let escaped = text.escape_debug();
        let bytes = escaped.clone().map(char::len_utf8).sum::<usize>();
        self.budget.charge(bytes - text.len())?;
        // Right alignment makes leading spaces invisible without delimiters.
        if text.starts_with(' ') || text.ends_with(' ') {
            self.budget.charge(2)?;
            return Ok(format!(r#""{escaped}""#));
        }
        if bytes == text.len() {
            return Ok(text);
        }
        Ok(escaped.collect())
    }

    // The lookup address can be just the suffix of a bytes32 identifier.
    // On a miss, let the scalar formatter preserve the original field.
    fn known_ticker(&self, field: &Field) -> Option<(Address, &'a str)> {
        let asset = field.asset?;
        let token = asset.address?;
        let info = self.context.token_registry.get(asset.chain_id, &token)?;
        Some((token, &info.symbol))
    }

    fn amount(&mut self, field: &Field) -> Result<FieldValue, Failure> {
        // Signed swap quantities describe direction. Format the magnitude
        // with wallet units, retaining the original sign and exact value.
        let (raw, negative) = match &field.value {
            Value::Int(n, _) => (n.unsigned_abs(), n.is_negative()),
            value => (value.uint().ok_or(Failure::Binding)?, false),
        };
        let mut icon = None;
        let mut display = match field.asset {
            Some(Asset {
                chain_id,
                address: Some(token),
            }) => {
                let (amount, path) = self.token(chain_id, token, raw, false)?;
                icon = path;
                match amount {
                    WalletConnectAmount::KnownToken { display, .. }
                    | WalletConnectAmount::RawToken { display, .. } => display,
                    _ => return Err(Failure::Binding),
                }
            }
            Some(Asset {
                chain_id,
                address: None,
            }) => {
                icon = railgun_ui::native_currency_icon_asset_path(chain_id)
                    .map(WalletIconSource::embedded);
                self.native(chain_id, raw)?
            }
            None => self.budget.write(format_args!(
                "{raw} raw token units (unknown token, decimals unknown)"
            ))?,
        };
        // Copy the same integer used for display, even when it came from a byte slice.
        let mut raw = raw.to_string();
        if negative {
            self.budget.charge(1)?;
            raw.insert(0, '-');
            display.insert(0, '-');
        }
        Ok(FieldValue::Amount {
            asset: field.asset,
            icon,
            raw,
            display,
        })
    }

    fn scalar(&mut self, field: &Field) -> Result<String, Failure> {
        let value = &field.value;
        let number = || value.uint().ok_or(Failure::Binding);
        match &field.item.formatter {
            Formatter::NftName(_) => {
                let collection = field
                    .asset
                    .and_then(|a| a.address)
                    .ok_or(Failure::Binding)?;
                return self
                    .budget
                    .write(format_args!("{collection} #{}", number()?));
            }
            Formatter::Unit { base, decimals, .. } => {
                let scaled = format::quantity(value, *decimals).ok_or(Failure::Binding)?;
                return self.budget.write(format_args!("{scaled}{base}"));
            }
            Formatter::Timestamp => {
                if let Some(date) = format::timestamp(number()?) {
                    return self.budget.write(format_args!("{date}"));
                }
            }
            Formatter::Duration => {
                return self
                    .budget
                    .write(format_args!("{}", format::duration(number()?)));
            }
            Formatter::ChainId => return self.budget.write(format_args!("Chain {}", number()?)),
            Formatter::Enum(values) => {
                let key = match value {
                    Value::Bool(v) => v.to_string(),
                    _ => number()?.to_string(),
                };
                return self
                    .budget
                    .write(format_args!("{}", values.get(&key).unwrap_or(&key)));
            }
            _ => {}
        }
        self.budget.write(format_args!("{}", format::raw(value)))
    }

    fn address(
        &mut self,
        address: Address,
        sources: &[NameSource],
        placeholders: &[Address],
        sender: Sender,
    ) -> Result<FieldValue, Failure> {
        if placeholders.contains(&address) {
            return match sender {
                Sender::Transaction(from) => self
                    .budget
                    .write(format_args!("Sender {from} (encoded as {address})")),
                Sender::Inferred(Some(from)) => self.budget.write(format_args!(
                    "Inferred sender {from} (encoded as {address})"
                )),
                Sender::Inferred(None) => self
                    .budget
                    .write(format_args!("Sender unknown (encoded as {address})")),
            }
            .map(FieldValue::Text);
        }
        let book = if sources.contains(&NameSource::Local) {
            self.context.public_address_book
        } else {
            &[]
        };
        let badge = super::party_badge(
            address,
            self.selected_account,
            self.context.public_accounts,
            book,
        );
        self.address_value(badge.review_address(address))
    }

    fn address_value(&mut self, mut value: ReviewAddress) -> Result<FieldValue, Failure> {
        self.budget.charge(value.display.len())?;
        if let Some(badge) = &mut value.badge {
            self.budget.charge(badge.len())?;
            badge.retain(super::safe_metadata_character);
        }
        Ok(FieldValue::Address(value))
    }

    fn label(&mut self, text: &str) -> Result<String, Failure> {
        self.budget.charge(text.len())?;
        sanitize_display_name(text).ok_or(Failure::Binding)
    }

    fn native(&mut self, chain_id: u64, raw: U256) -> Result<String, Failure> {
        let Some(chain) = self.chain(chain_id) else {
            return self
                .budget
                .write(format_args!("{raw} raw native units (decimals unknown)"));
        };
        let currency = super::display_native_currency(chain);
        let display = super::exact_native_amount(&currency, raw);
        self.budget.charge(display.len())?;
        Ok(display)
    }

    fn token(
        &mut self,
        chain_id: u64,
        token: Address,
        raw: U256,
        allowance: bool,
    ) -> Result<(WalletConnectAmount, Option<WalletIconSource>), Failure> {
        if let Some(info) = self.context.token_registry.get(chain_id, &token) {
            self.budget.charge(info.symbol.len())?;
        }
        let (amount, icon) = token_amount_on_chain(
            self.context,
            chain_id,
            token,
            raw,
            allowance,
            super::TokenDisplayMetadata::format_exact_amount,
        );
        match &amount {
            WalletConnectAmount::KnownToken { display, .. }
            | WalletConnectAmount::RawToken { display, .. }
            | WalletConnectAmount::Unlimited { display, .. } => {
                self.budget.charge(display.len())?;
            }
            _ => unreachable!("token amount"),
        }
        if let Some(usd) = amount.usd() {
            self.budget.charge(usd.len())?;
        }
        Ok((amount, icon))
    }
}
