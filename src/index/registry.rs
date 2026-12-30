//! What one module can use: its own names and those of every module it depends
//! on, combined in the same way as Odoo does when it loads them.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::data::mangle;
use super::python::{Comodel, Kind, Model};
use super::{Index, Module};

/// Fields that Odoo adds to every model.
const MAGIC_FIELDS: [(&str, Option<&str>); 6] = [
    ("id", None),
    ("display_name", None),
    ("create_uid", Some("res.users")),
    ("create_date", None),
    ("write_uid", Some("res.users")),
    ("write_date", None),
];

pub struct Registry<'a> {
    pub index: &'a Index,
    pub module: &'a str,
    /// The module itself and everything it depends on.
    pub modules: BTreeSet<&'a str>,
    /// Modules that Odoo installs by itself next to these. Their names may be
    /// available, but nothing guarantees it.
    companions: BTreeSet<&'a str>,
    /// Dependencies that are not in the index, or not completely. Without them
    /// nothing is certain.
    pub missing: BTreeSet<&'a str>,
    models: HashMap<&'a str, Vec<&'a Model>>,
    fields: RefCell<HashMap<&'a str, Rc<Fields<'a>>>>,
    /// XML ids of all these modules, and words that may become one in Python.
    ids: OnceCell<(HashSet<&'a str>, HashSet<String>)>,
}

/// All fields of a model, also inherited ones.
#[derive(Default)]
pub struct Fields<'a> {
    pub by_name: BTreeMap<&'a str, Field<'a>>,
    /// More fields may appear at runtime.
    pub open: bool,
}

#[derive(Clone, Default)]
pub struct Field<'a> {
    /// `Many2one`, `Char` and so on. Empty when it is not known.
    pub kind: &'a str,
    comodel: Option<&'a str>,
    dynamic: bool,
    related: Option<&'a str>,
}

/// The answer to "does this name exist?".
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup<'a> {
    Found,
    /// It exists, but in a module that is not a dependency.
    Elsewhere(&'a str),
    Missing,
    /// Not known for certain.
    Unsure,
}

/// The result of following a path such as `partner_id.country_id.code`.
#[derive(Debug, PartialEq, Eq)]
pub enum Path<'a> {
    /// The path exists and leads to this model, if it ends in a relation.
    Found(Option<&'a str>),
    /// This field does not exist on this model.
    Missing {
        model: &'a str,
        field: String,
    },
    Unsure,
}

impl<'a> Registry<'a> {
    pub fn new(index: &'a Index, module: &'a str) -> Self {
        let mut modules = BTreeSet::new();
        let mut missing = BTreeSet::new();
        let mut todo = vec!["base", module];
        while let Some(name) = todo.pop() {
            if modules.contains(name) || missing.contains(name) {
                continue;
            }
            let Some(found) = index.modules.get(name) else {
                missing.insert(name);
                continue;
            };
            // Names of a file that cannot be read are not known.
            if name != module && found.is_broken() {
                missing.insert(name);
            }
            modules.insert(name);
            let manifest = found.manifest();
            todo.extend(
                manifest
                    .iter()
                    .flat_map(|m| m.depends.iter().map(String::as_str)),
            );
        }
        if index.modules.get(module).is_none_or(Module::is_broken) {
            missing.insert(module);
        }
        let mut models: HashMap<&str, Vec<&Model>> = HashMap::new();
        for name in &modules {
            for model in index.modules[*name].python().flat_map(|file| &file.models) {
                models.entry(&model.name).or_default().push(model);
            }
        }
        Self {
            index,
            module,
            companions: companions(index, &modules),
            modules,
            missing,
            models,
            fields: RefCell::default(),
            ids: OnceCell::new(),
        }
    }

    /// Whether everything this module can use is known.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }

    pub fn model(&self, name: &str) -> Lookup<'a> {
        // A class that extends a model does not prove that the model exists.
        let classes = self.models.get(name).into_iter().flatten();
        if classes.into_iter().any(|class| class.is_new()) {
            return Lookup::Found;
        }
        // Models made by a user in Odoo start with `x_`.
        if !self.is_complete() || name.starts_with("x_") {
            return Lookup::Unsure;
        }
        let others = self.index.modules.iter();
        let owner = others
            .filter(|(_, module)| {
                let mut models = module.python().flat_map(|file| &file.models);
                models.any(|model| model.name == name && model.is_new())
            })
            .map(|(name, _)| name.as_str())
            .min();
        owner.map_or(Lookup::Missing, Lookup::Elsewhere)
    }

    pub fn is_companion(&self, module: &str) -> bool {
        self.companions.contains(module)
    }

    /// Another module that adds this field to the model, directly or by
    /// adding a parent that has it.
    pub fn field_elsewhere(&self, model: &str, field: &str) -> Option<&'a str> {
        let mut seen = HashSet::new();
        // Models to look at, and the module that made them a parent.
        let mut todo: Vec<(&str, Option<&'a str>)> = vec![(model, None), ("base", None)];
        while let Some((name, via)) = todo.pop() {
            if !seen.insert(name) {
                continue;
            }
            for (owner, module) in &self.index.modules {
                let via = via.or((!self.modules.contains(owner.as_str())).then_some(owner));
                let models = module.python().flat_map(|file| &file.models);
                for found in models.filter(|found| found.name == name) {
                    if via.is_some() && found.fields.iter().any(|known| known.name == field) {
                        return via;
                    }
                    let parents = found.inherit.iter().chain(&found.inherits);
                    todo.extend(parents.map(|parent| (parent.as_str(), via)));
                }
            }
        }
        None
    }

    pub fn model_names(&self) -> impl Iterator<Item = &'a str> {
        self.models.keys().copied()
    }

    /// Whether every class of the model is abstract, so that it has no records.
    pub fn is_abstract(&self, model: &str) -> bool {
        self.models
            .get(model)
            .is_some_and(|classes| classes.iter().all(|class| class.kind == Kind::Abstract))
    }

    pub fn fields(&self, model: &str) -> Option<Rc<Fields<'a>>> {
        let (&name, _) = self.models.get_key_value(model)?;
        Some(self.collect(name, &mut HashSet::new()))
    }

    fn collect(&self, name: &'a str, busy: &mut HashSet<&'a str>) -> Rc<Fields<'a>> {
        if let Some(fields) = self.fields.borrow().get(name) {
            return Rc::clone(fields);
        }
        let mut all = Fields::default();
        let Some(classes) = self.models.get(name).filter(|_| busy.insert(name)) else {
            // An unknown parent, which is reported where it is named.
            all.open = !busy.contains(name);
            return Rc::new(all);
        };
        // Only extended: its own fields are in a module that is not known.
        all.open = !classes.iter().any(|class| class.is_new());
        for (field, comodel) in MAGIC_FIELDS {
            let kind = if comodel.is_some() {
                "Many2one"
            } else {
                "Char"
            };
            let field_info = Field {
                kind,
                comodel,
                ..Field::default()
            };
            all.by_name.insert(field, field_info);
        }
        for class in classes {
            all.open |= class.dynamic;
            for field in &class.fields {
                let known = all.by_name.entry(&field.name).or_default();
                if !field.kind.is_empty() {
                    known.kind = &field.kind;
                }
                match &field.comodel {
                    Comodel::Named(name) => known.comodel = Some(name),
                    Comodel::Dynamic => known.dynamic = true,
                    Comodel::Unset => {}
                }
                known.related = field.related.as_deref().or(known.related);
            }
        }
        let parents = classes.iter().flat_map(|class| &class.inherit);
        let parents = parents.filter(|parent| *parent != name).map(String::as_str);
        let delegates = classes.iter().flat_map(|class| &class.inherits);
        let base = (name != "base").then_some("base");
        for parent in parents.chain(delegates.map(String::as_str)).chain(base) {
            let inherited = self.collect(parent, busy);
            all.open |= inherited.open;
            for (field, info) in &inherited.by_name {
                let known = all.by_name.entry(field).or_insert_with(|| info.clone());
                // An extension of an inherited field does not repeat everything.
                if known.kind.is_empty() {
                    known.kind = info.kind;
                }
                known.comodel = known.comodel.or(info.comodel);
                known.related = known.related.or(info.related);
            }
        }
        busy.remove(name);
        let all = Rc::new(all);
        // Within a cycle the result is not complete yet.
        if busy.is_empty() {
            self.fields.borrow_mut().insert(name, Rc::clone(&all));
        }
        all
    }

    /// The model that a relational field leads to; `None` when not certain.
    pub fn comodel(&self, model: &str, field: &str) -> Option<&'a str> {
        self.comodel_within(model, field, 8)
    }

    fn comodel_within(&self, model: &str, field: &str, depth: u8) -> Option<&'a str> {
        let fields = self.fields(model)?;
        let info = fields.by_name.get(field)?;
        if info.dynamic || info.comodel.is_some() {
            return info.comodel.filter(|_| !info.dynamic);
        }
        let mut current = model.to_owned();
        for step in info.related?.split('.') {
            let next = self.comodel_within(&current, step, depth.checked_sub(1)?)?;
            next.clone_into(&mut current);
        }
        self.models
            .get_key_value(current.as_str())
            .map(|(&name, _)| name)
    }

    /// Follows a path of fields, starting at a model.
    pub fn path(&self, model: &str, path: &str) -> Path<'a> {
        let Some((&(mut current), _)) = self.models.get_key_value(model) else {
            return Path::Unsure;
        };
        let mut steps = path.split('.').peekable();
        while let Some(step) = steps.next() {
            let Some(fields) = self.fields(current) else {
                return Path::Unsure;
            };
            let Some(field) = fields.by_name.get(step) else {
                // Fields made by a user in Odoo start with `x_`.
                let certain = self.is_complete() && !fields.open && !step.starts_with("x_");
                return if certain && !step.is_empty() {
                    Path::Missing {
                        model: current,
                        field: step.to_owned(),
                    }
                } else {
                    Path::Unsure
                };
            };
            let next = self.comodel(current, step);
            match next.and_then(|name| self.models.get_key_value(name)) {
                Some((&name, _)) => current = name,
                None if steps.peek().is_none() => {
                    let is_plain = !field.kind.is_empty() && !super::ast::is_relational(field.kind);
                    return if is_plain {
                        Path::Found(None)
                    } else {
                        Path::Unsure
                    };
                }
                // Parts of a date, or properties, whose names are data.
                None => return Path::Unsure,
            }
        }
        Path::Found(Some(current))
    }

    /// Looks up `module.name`.
    pub fn xml_id(&self, id: &str) -> Lookup<'a> {
        let Some((owner, name)) = id.split_once('.') else {
            return Lookup::Unsure;
        };
        if !self.is_complete() {
            return Lookup::Unsure;
        }
        let Some((owner, module)) = self.index.modules.get_key_value(owner) else {
            return Lookup::Unsure;
        };
        if !self.modules.contains(owner.as_str()) {
            return if module.is_broken() {
                Lookup::Unsure
            } else {
                Lookup::Elsewhere(owner)
            };
        }
        let (ids, made_in_code) = self.ids();
        if ids.contains(id) {
            return Lookup::Found;
        }
        // Odoo itself creates these from the code and the manifests.
        if let Some(model) = name.strip_prefix("model_") {
            let mut models = module.python().flat_map(|file| &file.models);
            if models.any(|found| mangle(&found.name) == model) {
                return Lookup::Found;
            }
            return Lookup::Missing;
        }
        // A record that brings its parent, such as `x_product_template` for `x`.
        let with_parent = |(at, _): (usize, &str)| {
            let id_of_child = &id[..id.len() - name.len() + at];
            ids.contains(id_of_child) || made_in_code.contains(id_of_child)
        };
        if name.match_indices('_').any(with_parent) && self.is_parent_id(name) {
            return Lookup::Unsure;
        }
        let made_by_odoo = [
            "field_",
            "selection_",
            "constraint_",
            "model_inherit_",
            "module_",
        ];
        // `account_*` stands for ids that code puts together.
        let mut starts = name.match_indices('_').map(|(at, _)| &name[..=at]);
        if made_by_odoo.iter().any(|start| name.starts_with(start))
            || name.starts_with(|first: char| first.is_ascii_digit())
            || made_in_code.contains(id)
            || made_in_code.contains(name)
            || starts.any(|start| made_in_code.contains(&format!("{owner}.{start}*")))
        {
            return Lookup::Unsure;
        }
        Lookup::Missing
    }

    /// Whether the id ends with the name of a model that others are made of.
    fn is_parent_id(&self, name: &str) -> bool {
        let classes = self.models.values().flatten();
        let mut parents = classes.flat_map(|class| &class.inherits);
        parents.any(|parent| name.ends_with(&format!("_{}", mangle(parent))))
    }

    /// All known XML ids, and texts in code that may be or start one.
    fn ids(&self) -> &(HashSet<&'a str>, HashSet<String>) {
        self.ids.get_or_init(|| {
            let mut ids = HashSet::new();
            let mut words = HashSet::new();
            for owner in &self.modules {
                let module = &self.index.modules[*owner];
                ids.extend(module.data().flat_map(|file| &file.ids).map(String::as_str));
                let in_python = module.python().flat_map(|file| &file.possible_ids);
                let in_data = module.data().flat_map(|file| &file.possible_ids);
                for word in in_python.chain(in_data) {
                    if word.ends_with('*') && !word.contains('.') {
                        words.insert(format!("{owner}.{word}"));
                    } else {
                        words.insert(word.clone());
                    }
                }
            }
            (ids, words)
        })
    }

    /// The XML ids that belong to a module, also when another module made them.
    pub fn xml_ids(&self, owner: &str) -> impl Iterator<Item = &'a str> + '_ {
        let prefix = format!("{owner}.");
        let ids = self.ids().0.iter().copied();
        ids.filter(move |id| id.starts_with(&prefix))
    }

    /// Whether the model or one of its parents defines this method.
    pub fn may_have_method(&self, model: &str, method: &str) -> bool {
        let mut todo = vec![model, "base"];
        let mut seen = HashSet::new();
        while let Some(name) = todo.pop() {
            if !seen.insert(name) {
                continue;
            }
            let Some(classes) = self.models.get(name) else {
                return true;
            };
            for class in classes {
                if class.dynamic || class.methods.iter().any(|known| known == method) {
                    return true;
                }
                todo.extend(class.inherit.iter().map(String::as_str));
            }
        }
        false
    }

    /// Whether this module or a dependency has an action that opens the model.
    pub fn is_shown(&self, model: &str) -> bool {
        let modules = self.modules.iter().map(|name| &self.index.modules[*name]);
        let mut files = modules.flat_map(Module::data);
        files.any(|file| file.shown.contains(model))
    }

    /// Whether any known module gives access to this model.
    pub fn has_access(&self, model: &str) -> bool {
        let name = mangle(model);
        let mut files = self.index.modules.values().flat_map(Module::data);
        files.any(|file| file.access.contains(&name))
    }
}

/// Every module that is installed automatically once `modules` are.
fn companions<'a>(index: &'a Index, modules: &BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    let automatic: Vec<(&str, &[String], &[String])> = index
        .modules
        .iter()
        .filter(|(name, _)| !modules.contains(name.as_str()))
        .filter_map(|(name, module)| {
            let manifest = module.manifest()?;
            let triggers = manifest.installs_with.as_deref()?;
            Some((name.as_str(), triggers, manifest.depends.as_slice()))
        })
        .collect();
    let mut found = BTreeSet::new();
    loop {
        let before = found.len();
        for (name, triggers, depends) in &automatic {
            let is_installed = |module: &String| {
                modules.contains(module.as_str()) || found.contains(module.as_str())
            };
            if triggers.iter().all(is_installed) {
                found.insert(*name);
                // Its dependencies are installed with it.
                let depends = depends.iter().map(String::as_str);
                found.extend(depends.filter(|name| !modules.contains(name)));
            }
        }
        if found.len() == before {
            return found;
        }
    }
}
