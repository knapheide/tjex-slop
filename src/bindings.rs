use indexmap::IndexMap;

use crate::keys::resolve_alias;

/// A named, bindable function.
#[derive(Clone, Debug)]
pub struct Function<A> {
    pub action: A,
    pub name: &'static str,
    pub description: Option<&'static str>,
}

/// Maps key names to actions of type `A`.
#[derive(Clone, Debug)]
pub struct KeyBindings<A> {
    pub functions: Vec<Function<A>>,
    /// Key name -> index into `functions`.
    pub bindings: IndexMap<String, usize>,
}

impl<A> Default for KeyBindings<A> {
    fn default() -> Self {
        KeyBindings {
            functions: Vec::new(),
            bindings: IndexMap::new(),
        }
    }
}

impl<A: Copy> KeyBindings<A> {
    pub fn add(
        &mut self,
        keys: &[&str],
        name: &'static str,
        description: Option<&'static str>,
        action: A,
    ) {
        let index = self.functions.len();
        self.functions.push(Function {
            action,
            name,
            description,
        });
        for key in keys {
            self.bindings.insert(resolve_alias(key).to_string(), index);
        }
    }

    pub fn get(&self, key: &str) -> Option<A> {
        self.bindings.get(key).map(|&i| self.functions[i].action)
    }

    /// The action of the function called `name`.
    pub fn find(&self, name: &str) -> Option<A> {
        self.functions
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.action)
    }

    /// Bind `key` (possibly an alias) to the function called `name`.
    pub fn bind(&mut self, key: &str, name: &str) -> Result<(), String> {
        let index = self
            .functions
            .iter()
            .position(|f| f.name == name)
            .ok_or_else(|| format!("Unknown function {name:?}"))?;
        self.bindings.insert(resolve_alias(key).to_string(), index);
        Ok(())
    }

    pub fn info(&self) -> Vec<FunctionInfo> {
        self.functions
            .iter()
            .enumerate()
            .map(|(i, f)| FunctionInfo {
                name: f.name,
                description: f.description,
                keys: self
                    .bindings
                    .iter()
                    .filter(|&(_, &j)| j == i)
                    .map(|(k, _)| k.clone())
                    .collect(),
            })
            .collect()
    }
}

/// Description of a function and the keys bound to it, used for documentation.
#[derive(Clone, Debug)]
pub struct FunctionInfo {
    pub name: &'static str,
    pub description: Option<&'static str>,
    pub keys: Vec<String>,
}
