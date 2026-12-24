//! Preset-owned variable choices. The scalar representation remains
//! readable for existing revisions. Only the selected value is resolved.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VariableValue {
    Text(String),
    Choices {
        values: Vec<String>,
        selected: usize,
    },
}
impl From<&str> for VariableValue {
    fn from(s: &str) -> Self {
        Self::Text(s.to_owned())
    }
}
impl VariableValue {
    pub fn values(&self) -> &[String] {
        match self {
            Self::Text(v) => std::slice::from_ref(v),
            Self::Choices { values, .. } => values,
        }
    }
    pub fn selected(&self) -> usize {
        match self {
            Self::Text(_) => 0,
            Self::Choices { selected, .. } => *selected,
        }
    }
    fn check(&self, i: usize) -> Result<()> {
        if i >= self.values().len() {
            return Err(Error::Invalid("Choose a value in the current list"));
        }
        Ok(())
    }
    pub fn select(&mut self, index: usize) -> Result<()> {
        self.check(index)?;
        if let Self::Choices { selected, .. } = self {
            *selected = index;
        }
        Ok(())
    }
    pub fn add(&mut self, value: String) {
        match self {
            Self::Text(existing) => {
                *self = Self::Choices {
                    values: vec![std::mem::take(existing), value],
                    selected: 0,
                }
            }
            Self::Choices { values, .. } => values.push(value),
        }
    }
    pub fn replace(&mut self, i: usize, value: String) -> Result<()> {
        self.check(i)?;
        match self {
            Self::Text(existing) => *existing = value,
            Self::Choices { values, .. } => values[i] = value,
        }
        Ok(())
    }
    pub fn remove(&mut self, i: usize) -> Result<()> {
        self.check(i)?;
        let Self::Choices { values, selected } = self else {
            return Err(Error::Invalid(
                "Remove the variable to delete its last value",
            ));
        };
        if values.len() == 1 {
            return Err(Error::Invalid(
                "Remove the variable to delete its last value",
            ));
        }
        values.remove(i);
        if i < *selected || *selected == values.len() {
            *selected -= 1;
        }
        if values.len() == 1 {
            *self = Self::Text(values.pop().unwrap());
        }
        Ok(())
    }
}

impl Preset {
    pub(super) fn check_variables(&self) -> Result<()> {
        for (name, value) in &self.variables {
            if name.is_empty() || !name.chars().all(valid) {
                return Err(Error::Invalid("Invalid variable name"));
            }
            value.check(value.selected())?;
        }
        Ok(())
    }
    pub fn selected_values(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.variables.iter().filter_map(|(key, value)| {
            value
                .values()
                .get(value.selected())
                .map(|v| (key.clone(), v.clone()))
        })
    }
    /// Copy whole lists, including the current selection, without linking
    /// future changes or overwriting anything in the destination.
    pub fn copy_variables(&mut self, source: &Self) -> Result<Vec<String>> {
        if source.local_only && !self.local_only {
            return Err(Error::Invalid(
                "Copy local variables into a local-only preset",
            ));
        }
        source.check_variables()?;
        let mut names = Vec::with_capacity(source.variables.len());
        for (name, value) in &source.variables {
            let mut key = name.clone();
            for suffix in 2.. {
                if !self.variables.contains_key(&key) {
                    break;
                }
                key = format!("{name}_{suffix}");
            }
            self.variables.insert(key.clone(), value.clone());
            names.push(key);
        }
        Ok(names)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choices_and_safe_copy_across_revisions() -> Result<()> {
        let mut doc = Preset::default();
        let old: VariableValue = serde_json::from_str("\"home, alone\"").unwrap();
        doc.variables.insert("scene".into(), old);
        let value = doc.variables.get_mut("scene").unwrap();
        value.add("雨の中".into());
        value.add("outside".into());
        assert!(value.select(3).is_err());
        value.select(1)?;
        let mut copy = doc.clone();
        copy.variables.insert("scene_2".into(), "other".into());
        assert_eq!(copy.copy_variables(&doc)?, ["scene_3"]);
        let selected = copy.variables.get_mut("scene_3").unwrap();
        selected.remove(0)?;
        assert_eq!(selected.selected(), 0);
        selected.remove(0)?;
        assert!(selected.remove(0).is_err());
        assert_eq!(selected.values(), &["outside"]);
        assert_eq!(doc.selected_values().next().unwrap().1, "雨の中");
        let encoded = serde_json::to_string(&doc).unwrap();
        assert_eq!(serde_json::from_str::<Preset>(&encoded).unwrap(), doc);
        doc.local_only = true;
        assert!(copy.copy_variables(&doc).is_err());
        doc.variables.insert(
            "broken".into(),
            VariableValue::Choices {
                values: vec![],
                selected: 0,
            },
        );
        assert!(doc.validate().is_err());
        Ok(())
    }
}
