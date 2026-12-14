use alloy::{
    dyn_abi::{DynSolType, Specifier},
    json_abi::{Function, Param},
};
use eyre::{OptionExt, Result, ensure};

pub(super) fn shape(function: &Function) -> Result<DynSolType> {
    let params = function
        .inputs
        .iter()
        .map(Specifier::resolve)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(DynSolType::Tuple(params))
}

// Alloy Core 1.7.3 only accepts bare types inside tuples. On each Core upgrade
// check for alloy-rs/core#1281. Once Function::parse accepts the original keys,
// remove this adapter after comparing selectors, shapes and named bindings for
// the entire pin. This is independent of the decoder's SOL_NAME workaround.
pub(super) fn parse(key: &str) -> Result<Function> {
    if let Ok(function) = Function::parse(key) {
        return Ok(function);
    }
    let (name, args) = key
        .strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .ok_or_eyre("invalid signature")?;
    let named = parameters(args)?;
    let mut function = Function::parse(&format!("{name}({})", bare(&named)))?;
    restore_names(&mut function.inputs, named)?;
    Ok(function)
}

fn bare(params: &[Param]) -> String {
    params
        .iter()
        .map(Param::selector_type)
        .collect::<Vec<_>>()
        .join(",")
}

// Split only at the current depth. Alloy parses every component (including its
// identifier and dimensions) and the function itself.
fn parameters(list: &str) -> Result<Vec<Param>> {
    let mut depth = 0_i32;
    list.split(|ch| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        ch == ',' && depth == 0
    })
    .map(|part| {
        let part = part.trim();
        let Some(inner) = part
            .strip_prefix('(')
            .or_else(|| part.strip_prefix("tuple("))
        else {
            return Ok(Param::parse(part)?);
        };
        let (body, suffix) = inner.rsplit_once(')').ok_or_eyre("unclosed tuple")?;
        let named = parameters(body)?;
        let mut param = Param::parse(&format!("({}){suffix}", bare(&named)))?;
        restore_names(&mut param.components, named)?;
        Ok(param)
    })
    .collect()
}

fn restore_names(parsed: &mut [Param], named: Vec<Param>) -> Result<()> {
    ensure!(parsed.len() == named.len(), "tuple component count changed");
    for (param, original) in parsed.iter_mut().zip(named) {
        ensure!(param.ty == original.ty, "tuple component type changed");
        param.name = original.name;
        restore_names(&mut param.components, original.components)?;
    }
    Ok(())
}
