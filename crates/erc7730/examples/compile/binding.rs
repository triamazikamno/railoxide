use alloy::{
    dyn_abi::{DynSolType, Specifier},
    json_abi::Param,
};
use erc7730::plan::{Binding, Step};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};

/// A scope carries both Alloy's named tree and its resolved (unnamed) type.
/// Array selectors advance the type while retaining the element's tuple names.
#[derive(Clone)]
pub(super) struct Scope<'a> {
    components: &'a [Param],
    ty: DynSolType,
    steps: Vec<Step>,
}

impl<'a> Scope<'a> {
    pub(super) const fn root(params: &'a [Param]) -> Self {
        Self {
            components: params,
            ty: DynSolType::Tuple(Vec::new()),
            steps: Vec::new(),
        }
    }

    pub(super) const fn typed(ty: DynSolType) -> Self {
        Self {
            components: &[],
            ty,
            steps: Vec::new(),
        }
    }

    pub(super) fn group(&self, root: &Self, path: &str) -> Result<Self> {
        let scope = self.descend(root, path)?;
        ensure!(
            matches!(
                scope.ty,
                DynSolType::Tuple(_) | DynSolType::CustomStruct { .. }
            ),
            "group path {path} is not a tuple"
        );
        Ok(scope)
    }

    pub(super) fn binding(&self) -> Binding {
        Binding::Argument(self.steps.clone())
    }

    pub(super) fn resolve(&self, root: &Self, path: &str) -> Result<(Binding, DynSolType)> {
        Ok(match path {
            "@.from" => (Binding::From, DynSolType::Address),
            "@.to" => (Binding::To, DynSolType::Address),
            "@.value" if matches!(root.ty, DynSolType::Tuple(_)) => {
                (Binding::Value, DynSolType::Uint(256))
            }
            "@.chainId" => (Binding::ChainId, DynSolType::Uint(256)),
            _ => {
                let item = self.descend(root, path)?;
                (item.binding(), item.ty)
            }
        })
    }

    fn descend(&self, root: &Self, path: &str) -> Result<Self> {
        let (mut current, rest) = match path.strip_prefix("#.") {
            Some(absolute) => (root.clone(), absolute),
            None => (self.clone(), path),
        };
        for segment in rest.split('.') {
            current
                .advance(segment)
                .wrap_err_with(|| format!("unbound path {path} at {segment}"))?;
        }
        Ok(current)
    }

    fn advance(&mut self, segment: &str) -> Result<()> {
        if let Some(selector) = segment.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            return self.select(selector);
        }
        if let DynSolType::CustomStruct {
            prop_names, tuple, ..
        } = &self.ty
        {
            let mut matches = prop_names
                .iter()
                .enumerate()
                .filter(|(_, name)| *name == segment);
            let (index, _) = matches.next().ok_or_eyre("unknown typed member")?;
            ensure!(matches.next().is_none(), "ambiguous typed member");
            self.steps.push(Step::Component(index.try_into()?));
            self.ty = tuple[index].clone();
            return Ok(());
        }
        ensure!(
            !segment.is_empty() && matches!(self.ty, DynSolType::Tuple(_)),
            "expected tuple member"
        );
        let mut matches = self
            .components
            .iter()
            .enumerate()
            .filter(|(_, p)| p.name == segment);
        let (index, param) = matches.next().ok_or_eyre("unknown component")?;
        ensure!(matches.next().is_none(), "ambiguous component");
        self.steps.push(Step::Component(index.try_into()?));
        self.ty = param.resolve()?;
        self.components = &param.components;
        Ok(())
    }

    fn select(&mut self, selector: &str) -> Result<()> {
        use DynSolType as T;
        if let Some((start, end)) = selector.split_once(':') {
            ensure!(
                matches!(
                    self.ty,
                    T::Bytes | T::String | T::FixedBytes(_) | T::Int(_) | T::Uint(_)
                ),
                "expected a byte slice"
            );
            let bound = |s: &str| (!s.is_empty()).then(|| s.parse::<i32>()).transpose();
            let (start, end) = (bound(start)?, bound(end)?);
            self.steps.push(Step::Slice(start, end));
            self.ty = T::Bytes;
            return Ok(());
        }
        let (T::Array(element) | T::FixedArray(element, _)) = &self.ty else {
            return Err(eyre!("expected array"));
        };
        let step = if selector.is_empty() {
            Step::Each
        } else {
            let index = selector.parse::<i32>()?;
            if let T::FixedArray(_, len) = &self.ty {
                let len = i32::try_from(*len)?;
                ensure!(
                    (-len..len).contains(&index),
                    "fixed array index out of bounds"
                );
            }
            Step::Index(index)
        };
        self.steps.push(step);
        self.ty = (**element).clone();
        Ok(())
    }
}
