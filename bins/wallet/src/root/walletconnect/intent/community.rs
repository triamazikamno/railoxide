//! Wallet presentation of an immutable ERC-7730 decode. Child bindings are
//! inferences even when the selected bytes match a wallet built-in.

use alloy::primitives::{Address, U256};
use erc7730::{
    Asset, Call, Failure, Field, Operation, TextBudget, Value, format,
    plan::{Formatter, NameSource},
};
use wallet_ops::{WalletConnectDecodedCallKind as Kind, is_bidi_control, sanitize_display_name};

use super::{
    EffectiveChainConfig, WalletConnectAmount, WalletConnectIntentContext, WalletConnectRisk,
    is_trusted_wrapped_native, token_amount_on_chain, token_operation_risks,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::root::walletconnect) struct Description {
    pub intent: String,
    pub fields: Vec<Row>,
    /// A container can lose its rows while its children remain inspectable.
    pub field_failure: Option<Failure>,
    pub children: Vec<InferredCall>,
    pub partial: bool,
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
    Amount {
        asset: Option<Asset>,
        raw: Value,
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
                InferredCall {
                    call: op.call.clone(),
                    native_display,
                    interpretation,
                }
            })
            .collect();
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
        // Never bypass a limit that stopped descent.
        let interpretation = match &op.description {
            Err(
                reason @ (Failure::Depth
                | Failure::Calls
                | Failure::Bytes
                | Failure::Fields
                | Failure::Text),
            ) => Interpretation::Opaque(*reason),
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
            fields.push(Row {
                group: field.group.map(label).transpose()?,
                label: label(&field.item.label)?,
                value: self.value(field, sender)?,
            });
        }
        Ok(fields)
    }

    fn built_in(&mut self, call: &Call) -> Result<Option<Interpretation>, Failure> {
        let Some(target) = call.to else {
            return Ok(None);
        };
        let kind = Kind::from_calldata(&call.data, call.value);
        let wrapped = self
            .chain(call.chain_id)
            .is_some_and(|chain| is_trusted_wrapped_native(chain, call.to));
        let token_amount = match kind {
            Kind::NativeTransfer => None,
            Kind::WrappedDeposit if wrapped => None,
            Kind::WrappedWithdraw { amount } if wrapped => Some(amount),
            Kind::Erc20Transfer { amount, .. }
            | Kind::Erc20TransferFrom { amount, .. }
            | Kind::Erc20Approve { amount, .. } => Some(amount),
            _ => return Ok(None),
        };
        let approval = matches!(kind, Kind::Erc20Approve { .. });
        let token_amount = token_amount
            .map(|raw| {
                self.token(call.chain_id, target, raw, approval)
                    .map(Box::new)
            })
            .transpose()?;
        let allowance_owner = approval.then_some("Allowance owner unknown");
        if let Some(label) = allowance_owner {
            self.budget.charge(label.len())?;
        }
        let warnings = self.warnings(&kind, call.value, token_amount.as_deref())?;
        Ok(Some(Interpretation::BuiltIn {
            kind,
            token_amount,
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
        if matches!(
            field.item.formatter,
            Formatter::Amount | Formatter::TokenAmount(_)
        ) {
            return self.amount(field);
        }
        let mut text = self.scalar(field, sender)?;
        text.retain(|c| !c.is_control() && !is_bidi_control(c));
        Ok(FieldValue::Text(text))
    }

    fn amount(&mut self, field: &Field) -> Result<FieldValue, Failure> {
        // Signed swap quantities describe direction. Format the magnitude
        // with wallet units, retaining the original sign and exact value.
        let (raw, negative) = match &field.value {
            Value::Int(n, _) => (n.unsigned_abs(), n.is_negative()),
            value => (value.uint().ok_or(Failure::Binding)?, false),
        };
        let mut display = match field.asset {
            Some(Asset {
                chain_id,
                address: Some(token),
            }) => match self.token(chain_id, token, raw, false)? {
                WalletConnectAmount::KnownToken { display, .. }
                | WalletConnectAmount::RawToken { display, .. } => display,
                _ => return Err(Failure::Binding),
            },
            Some(Asset {
                chain_id,
                address: None,
            }) => self.native(chain_id, raw)?,
            None => self.budget.write(format_args!(
                "{raw} raw token units (unknown token, decimals unknown)"
            ))?,
        };
        if negative {
            self.budget.charge(1)?;
            display.insert(0, '-');
        }
        Ok(FieldValue::Amount {
            asset: field.asset,
            raw: field.value.clone(),
            display,
        })
    }

    fn scalar(&mut self, field: &Field, sender: Sender) -> Result<String, Failure> {
        let value = &field.value;
        let number = || value.uint().ok_or(Failure::Binding);
        match &field.item.formatter {
            Formatter::AddressName {
                sources,
                sender_address,
                ..
            } => {
                if let Some(address) = value.address() {
                    return self.address(address, sources, sender_address, sender);
                }
            }
            Formatter::NftName(_) => {
                let collection = field
                    .asset
                    .and_then(|a| a.address)
                    .ok_or(Failure::Binding)?;
                return self
                    .budget
                    .write(format_args!("{collection} #{}", number()?));
            }
            Formatter::TokenTicker(_) => {
                if let Some(Asset {
                    chain_id,
                    address: Some(token),
                }) = field.asset
                    && let Some(info) = self.context.token_registry.get(chain_id, &token)
                {
                    return self.budget.write(format_args!("{} ({token})", info.symbol));
                }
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
    ) -> Result<String, Failure> {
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
            };
        }
        if sources.contains(&NameSource::Local)
            && let Some(entry) = self
                .context
                .public_address_book
                .iter()
                .find(|e| e.address == address)
        {
            return self
                .budget
                .write(format_args!("{} ({address})", entry.label));
        }
        self.budget.write(format_args!("{address}"))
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
        let units = &chain.native_currency;
        self.budget.charge(units.symbol.len())?;
        let display = units.format_amount(raw);
        self.budget.charge(display.len() - units.symbol.len())?;
        Ok(display)
    }

    fn token(
        &mut self,
        chain_id: u64,
        token: Address,
        raw: U256,
        allowance: bool,
    ) -> Result<WalletConnectAmount, Failure> {
        if let Some(info) = self.context.token_registry.get(chain_id, &token) {
            self.budget.charge(info.symbol.len())?;
        }
        let (amount, _) = token_amount_on_chain(self.context, chain_id, token, raw, allowance);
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
        Ok(amount)
    }
}
