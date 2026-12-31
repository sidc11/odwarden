//! Names that do not exist, checked in a repository next to a small copy of
//! the structure of Odoo.

mod common;

use std::collections::BTreeSet;
use std::fs;

use common::TestRepo;

/// Files of the pretended Odoo source, relative to `odoo_path`.
const ODOO: [(&str, &str); 15] = [
    (
        "odoo/release.py",
        "version_info = (20, 0, 0, FINAL, 0, '')\n",
    ),
    (
        "odoo/addons/base/__manifest__.py",
        "{'name': 'Base', 'data': ['data.xml']}",
    ),
    (
        "odoo/addons/base/models/models.py",
        "class Base(models.AbstractModel):\n    _name = 'base'\n\n\
         class Users(models.Model):\n    _name = 'res.users'\n    \
         _inherits = {'res.partner': 'partner_id'}\n    \
         partner_id = fields.Many2one('res.partner')\n\n\
         class Partner(models.Model):\n    _name = _description = 'res.partner'\n    \
         name = fields.Char()\n    email = fields.Char()\n    \
         country_id = fields.Many2one('res.country')\n    \
         child_ids = fields.One2many('res.partner', 'parent_id')\n    \
         parent_id = fields.Many2one('res.partner')\n\n\
         class Country(models.Model):\n    _name = 'res.country'\n    code = fields.Char()\n",
    ),
    (
        "odoo/addons/base/models/views.py",
        "class View(models.Model):\n    _name = 'ir.ui.view'\n    name = fields.Char()\n    \
         model = fields.Char()\n    arch = fields.Text()\n    type = fields.Char()\n    \
         inherit_id = fields.Many2one('ir.ui.view')\n\n\
         class Action(models.Model):\n    _name = 'ir.actions.act_window'\n    \
         name = fields.Char()\n    res_model = fields.Char()\n    view_mode = fields.Char()\n    \
         domain = fields.Char()\n\n\
         class Access(models.Model):\n    _name = 'ir.access'\n    name = fields.Char()\n    \
         model_id = fields.Many2one('ir.model')\n    group_id = fields.Many2one('res.groups')\n    \
         operation = fields.Char()\n    domain = fields.Char()\n\n\
         class Model(models.Model):\n    _name = 'ir.model'\n\n\
         class Groups(models.Model):\n    _name = 'res.groups'\n\n\
         class Config(models.Model):\n    _name = 'ir.config_parameter'\n",
    ),
    (
        "odoo/addons/base/data.xml",
        "<odoo><record id='group_user' model='res.groups'/>\
         <menuitem id='menu_root'/><record id='view_partner' model='ir.ui.view'/></odoo>",
    ),
    (
        "addons/sale/__manifest__.py",
        "{'name': 'Sale', 'depends': ['base'], 'data': ['sale.xml', 'ir.access.csv']}",
    ),
    (
        "addons/sale/models.py",
        "class Thread(models.AbstractModel):\n    _name = 'sale.mixin'\n    \
         mixed = fields.Char()\n\n\
         class Order(models.Model):\n    _name = 'sale.order'\n    \
         _inherit = ['sale.mixin']\n    \
         partner_id = fields.Many2one('res.partner')\n    \
         date = fields.Date()\n    \
         line_ids = fields.One2many('sale.line', 'order_id')\n\n\
         class Line(models.Model):\n    _name = 'sale.line'\n    \
         order_id = fields.Many2one('sale.order')\n    quantity = fields.Float()\n",
    ),
    (
        "addons/sale/sale.xml",
        "<odoo><record id='action_sale' model='ir.actions.act_window'/>\
         <record id='view_sale' model='ir.ui.view'/></odoo>",
    ),
    (
        "addons/sale/ir.access.csv",
        "id,name,model_id\na,a,sale.order\nb,b,sale.line\n",
    ),
    (
        "addons/stock/__manifest__.py",
        "{'name': 'Stock', 'depends': ['base'], 'data': ['stock.xml']}",
    ),
    (
        "addons/stock/models.py",
        "class Move(models.Model):\n    _name = 'stock.move'\n\n\
         class Partner(models.Model):\n    _inherit = 'res.partner'\n    \
         stock_note = fields.Char()\n",
    ),
    (
        "addons/stock/stock.xml",
        "<odoo><record id='group_stock' model='res.groups'/></odoo>",
    ),
    // Installed by Odoo itself as soon as `sale` is.
    (
        "addons/sale_extra/__manifest__.py",
        "{'name': 'Extra', 'depends': ['sale'], 'auto_install': True}",
    ),
    (
        "addons/sale_extra/models.py",
        "class Extra(models.Model):\n    _name = 'sale.extra'\n",
    ),
    ("addons/README.md", "not a module"),
];

const MANIFEST: &str = "{'name': 'Shop', 'depends': ['sale'], 'data': [\n\
                        'security/ir.access.csv', 'views/shop.xml']}\n";
const ACCESS: &str = "id,name,model_id,group_id/id,operation,domain\n\
                      shop,shop,shop.shop,base.group_user,crud,\n";
const MODEL: &str = "class Shop(models.Model):\n    _name = 'shop.shop'\n    \
                     name = fields.Char()\n    \
                     order_id = fields.Many2one('sale.order')\n";

/// A repository with the module `shop`, committed.
fn shop() -> TestRepo {
    let repo = TestRepo::new();
    for (path, content) in ODOO {
        let path = repo.temp.path().join("odoo").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    repo.write("odwarden.toml", "odoo_path = '../odoo'\n");
    repo.write("shop/__manifest__.py", MANIFEST);
    repo.write("shop/__init__.py", "from . import models\n");
    repo.write("shop/models/__init__.py", "from . import shop, code\n");
    repo.write("shop/models/shop.py", MODEL);
    repo.write("shop/models/code.py", "");
    repo.write("shop/security/ir.access.csv", ACCESS);
    repo.write("shop/views/shop.xml", "<odoo/>\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "shop"]);
    repo
}

/// The findings for the staged changes, as `file:line rule`.
fn findings(repo: &TestRepo) -> Vec<String> {
    let done = repo.odwarden(&["check", "--format", "json"]);
    let report: serde_json::Value = serde_json::from_str(&done.text).expect(&done.text);
    let findings = report["findings"].as_array().unwrap();
    let findings = findings.iter().map(|finding| {
        let file = finding["file"].as_str().unwrap();
        let name = file.rsplit('/').next().unwrap();
        let rule = finding["rule"].as_str().unwrap();
        format!("{name}:{} {rule}", finding["line"])
    });
    findings.collect()
}

/// Every sample goes into its own change of one file.
fn check_all(path: &str, samples: &[(&str, &[&str])]) {
    let repo = shop();
    for (code, expected) in samples {
        repo.write(path, code);
        repo.git(&["add", "."]);
        assert_eq!(findings(&repo), *expected, "{code}");
    }
}

const NOTHING: &[&str] = &[];

#[test]
fn python_names() {
    let class =
        |body: &str| format!("class Shop(models.Model):\n    _inherit = 'shop.shop'\n{body}\n");
    let method = |line: &str| class(&format!("    def f(self):\n        {line}"));
    let model: &[&str] = &["code.py:3 odoo/unknown-model"];
    let field: &[&str] = &["code.py:3 odoo/unknown-field"];
    let in_method: &[&str] = &["code.py:4 odoo/unknown-field"];
    let samples: Vec<(String, &[&str])> = vec![
        // Models
        ("class A(models.Model):\n    _inherit = 'sale.order'\n".into(), NOTHING),
        (
            "class A(models.Model):\n    _inherit = 'sale.orders'\n".into(),
            &["code.py:2 odoo/unknown-model"],
        ),
        (
            "class A(models.AbstractModel):\n    _name = 'a.b'\n    _inherit = ['sale.mixin', 'x.y']\n"
                .into(),
            model,
        ),
        (class("    a_id = fields.Many2one('res.partner')"), NOTHING),
        (class("    a_id = fields.Many2one(comodel_name='res.partners')"), model),
        (method("self.env['res.partner'].browse(1)"), NOTHING),
        (
            method("self.env['res.partners'].browse(1)"),
            &["code.py:4 odoo/unknown-model"],
        ),
        // Built at runtime, tested first, or made by a user.
        (method("self.env['res.' + kind].browse(1)"), NOTHING),
        (method("return 'a.b' in self.env and self.env['a.b']"), NOTHING),
        (method("self.env['x_custom'].browse(1)"), NOTHING),
        (method("os_env['HOME']; env['HOME']"), NOTHING),
        // Fields
        (class("    @api.depends('order_id.partner_id.country_id.code')\n    def f(self): pass"), NOTHING),
        (class("    @api.depends('order_id.partner_ids.name')\n    def f(self): pass"), field),
        (class("    @api.depends('order_id.mixed', 'create_uid.email')\n    def f(self): pass"), NOTHING),
        (class("    @api.depends(lambda self: self._names())\n    def f(self): pass"), NOTHING),
        (class("    @api.depends('x_studio')\n    def f(self): pass"), NOTHING),
        (class("    country = fields.Char(related='order_id.partner_id.country_id.code')"), NOTHING),
        (class("    country = fields.Char(related='order_id.partner_id.country.code')"), field),
        (method("self.search([('name', '=', 1), '|', (1, '=', 1)])"), NOTHING),
        (method("self.search([('named', '=', 1)])"), in_method),
        (method("self.env['sale.order'].sudo().search([('date.month_number', '=', 1)])"), NOTHING),
        (method("self.env['sale.order'].sudo().search([('dates', '=', 1)])"), in_method),
        (
            method("self.env['sale.order'].search([('line_ids', 'any', [('amount', '=', 1)])])"),
            in_method,
        ),
        (method("self.search(Domain('named', '=', 1) & Domain('name', '=', 1))"), in_method),
        // `res.users` has the fields of `res.partner` through `_inherits`.
        (method("self.env['res.users'].search([('email', '=', 1)])"), NOTHING),
        (method("self.env['res.users'].search([('emails', '=', 1)])"), in_method),
        (method("self.search(domain + [(name, '=', 1)])"), NOTHING),
        (method("records.search([('named', '=', 1)])"), NOTHING),
        (class("    a_id = fields.Many2one('res.partner', domain=\"[('emails', '=', 1)]\")"), field),
        (class("    a_id = fields.Many2one('res.partner', domain=[('email', '=', 1)])"), NOTHING),
        // XML ids
        (method("self.env.ref('sale.action_sale')"), NOTHING),
        (method("self.env.ref('sale.action_sales')"), &["code.py:4 odoo/unknown-xml-id"]),
        (method("self.env.ref('sale.action_sales', raise_if_not_found=False)"), NOTHING),
        (method("self.env.ref('sale.' + name)"), NOTHING),
        (method("self.env.ref('sale.model_sale_order')"), NOTHING),
        (method("self.env.user.has_group('base.group_admin')"), &["code.py:4 odoo/unknown-xml-id"]),
        (class("    a = fields.Char(groups='base.group_user,!base.group_user')"), NOTHING),
        (class("    a = fields.Char(groups='base.group_boss')"), &["code.py:3 odoo/unknown-xml-id"]),
    ];
    let samples: Vec<(&str, &[&str])> = samples.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    check_all("shop/models/code.py", &samples);
}

#[test]
fn names_in_views_and_data() {
    let view = |arch: &str| {
        format!(
            "<odoo>\n<record id='v' model='ir.ui.view'>\n<field name='model'>shop.shop</field>\n\
             <field name='arch' type='xml'>\n{arch}\n</field>\n</record>\n</odoo>\n"
        )
    };
    let extension = |arch: &str| {
        view(arch).replace(
            "<field name='arch'",
            "<field name='inherit_id' ref='sale.view_sale'/><field name='arch'",
        )
    };
    let data = |line: &str| format!("<odoo>\n{line}\n</odoo>\n");
    let field: &[&str] = &["shop.xml:5 odoo/unknown-field"];
    let id: &[&str] = &["shop.xml:2 odoo/unknown-xml-id"];
    let samples: Vec<(String, &[&str])> = vec![
        (
            view(
                "<form><field name='name'/><field name='order_id' domain=\"[('date', '=', 1)]\"/></form>",
            ),
            NOTHING,
        ),
        (view("<form><field name='title'/></form>"), field),
        (
            view("<form><field name='order_id' domain=\"[('dates', '=', 1)]\"/></form>"),
            field,
        ),
        (
            view("<search><filter name='a' domain=\"[('title', '=', 1)]\"/></search>"),
            field,
        ),
        (
            view("<search><filter name='a' context=\"{'group_by': 'order_id'}\"/></search>"),
            NOTHING,
        ),
        (
            view("<search><filter name='a' context=\"{'group_by': 'title'}\"/></search>"),
            field,
        ),
        (
            view("<list><button groups='base.group_user' name='%(sale.action_sale)d'/></list>"),
            NOTHING,
        ),
        (
            view("<list><button groups='base.group_boss'/></list>"),
            &["shop.xml:5 odoo/unknown-xml-id"],
        ),
        (
            view("<list><button name='%(sale.action_buy)d'/></list>"),
            &["shop.xml:5 odoo/unknown-xml-id"],
        ),
        // The model of a changed view can be the one of a list inside it.
        (
            extension("<xpath expr='//list' position='inside'><field name='name'/></xpath>")
                .replace("shop.shop", "sale.order"),
            field,
        ),
        (
            extension("<xpath expr='//list' position='inside'><field name='quantity'/></xpath>")
                .replace("shop.shop", "sale.order"),
            NOTHING,
        ),
        // Data
        (
            data("<record id='a' model='res.partner'><field name='name'>A</field></record>"),
            NOTHING,
        ),
        (
            data("<record id='a' model='res.partners'/>"),
            &["shop.xml:2 odoo/unknown-model"],
        ),
        (
            data("<record id='a' model='res.partner'><field name='names'>A</field></record>"),
            &["shop.xml:2 odoo/unknown-field"],
        ),
        (
            data("<record id='a' model='shop.shop'><field name='order_id' ref='b'/></record>"),
            id,
        ),
        (
            data(
                "<record id='a' model='shop.shop' forcecreate='0'><field name='order_id' ref='b'/></record>",
            ),
            NOTHING,
        ),
        (
            data(
                "<record id='a' model='shop.shop'><field name='order_id' eval=\"ref('sale.wrong')\"/></record>",
            ),
            id,
        ),
        (
            data("<menuitem id='m' parent='base.menu_root' action='sale.action_sale'/>"),
            NOTHING,
        ),
        (data("<menuitem id='m' parent='base.menu_top'/>"), id),
        (data("<menuitem id='m' action='action_shop'/>"), id),
        (data("<template id='t' inherit_id='base.layout'/>"), id),
        (
            data("<record id='base.group_boss' model='res.groups'/>"),
            id,
        ),
        (
            data("<record id='base.group_user' model='res.groups'/>"),
            NOTHING,
        ),
        (
            data(
                "<record id='a' model='ir.actions.act_window'><field name='res_model'>shop.shop</field>\
                  <field name='domain'>[('title', '=', 1)]</field></record>",
            ),
            &["shop.xml:2 odoo/unknown-field"],
        ),
    ];
    let samples: Vec<(&str, &[&str])> = samples.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    check_all("shop/views/shop.xml", &samples);
}

#[test]
fn names_in_access_rows() {
    let row = |row: &str| format!("{ACCESS}{row}\n");
    let samples = [
        (
            row("a,\"a,\"\"b\",sale.order,,r,\"[('date', '=', 1)]\""),
            NOTHING,
        ),
        (
            row("a,a,sale.orders,,r,"),
            &["ir.access.csv:3 odoo/unknown-model"],
        ),
        (
            row("a,a,sale.order,base.group_boss,r,"),
            &["ir.access.csv:3 odoo/unknown-xml-id"],
        ),
        (
            row("a,a,sale.order,,r,\"[('dates', '=', 1)]\""),
            &["ir.access.csv:3 odoo/unknown-field"],
        ),
    ];
    let samples: Vec<(&str, &[&str])> = samples.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    check_all("shop/security/ir.access.csv", &samples);
}

#[test]
fn names_of_modules_that_are_not_a_dependency() {
    let class =
        |body: &str| format!("class Shop(models.Model):\n    _inherit = 'shop.shop'\n{body}\n");
    check_all(
        "shop/models/code.py",
        &[
            (
                &class("    move_id = fields.Many2one('stock.move')"),
                &["code.py:3 odoo/missing-depends"],
            ),
            (
                "class M(models.Model):\n    _inherit = 'stock.move'\n",
                &["code.py:2 odoo/missing-depends"],
            ),
            (
                &class("    note = fields.Char(related='order_id.partner_id.stock_note')"),
                &["code.py:3 odoo/missing-depends"],
            ),
            // May only run when the other module is installed.
            (
                &class("    def f(self):\n        self.env['stock.move'].browse(1)"),
                NOTHING,
            ),
            ("from odoo.addons.stock import models\n", NOTHING),
            // Odoo installs `sale_extra` together with `sale`.
            (
                &class("    extra_id = fields.Many2one('sale.extra')"),
                NOTHING,
            ),
        ],
    );
    check_all(
        "shop/views/shop.xml",
        &[(
            "<odoo>\n<menuitem id='m' groups='stock.group_stock'/>\n</odoo>\n",
            &["shop.xml:2 odoo/missing-depends"],
        )],
    );
    check_all(
        "shop/static/src/shop.js",
        &[
            (
                "import { a } from \"@sale/a\";\nimport { b } from \"@odoo/owl\";\n",
                NOTHING,
            ),
            (
                "import {\n    a,\n} from \"@stock/a\";\n",
                &["shop.js:3 odoo/missing-depends"],
            ),
        ],
    );
}

#[test]
fn new_models_need_access_rights() {
    let action = |model: &str| {
        format!(
            "<odoo><record id='a' model='ir.actions.act_window'>\
             <field name='res_model'>{model}</field></record></odoo>\n"
        )
    };
    let repo = shop();
    repo.write(
        "shop/models/code.py",
        "class A(models.Model):\n    _name = 'shop.a'\n",
    );
    repo.git(&["add", "."]);
    // Nobody can open it, so it may be meant for code only.
    assert_eq!(findings(&repo), NOTHING);
    repo.write("shop/views/shop.xml", action("shop.a"));
    repo.git(&["add", "."]);
    assert_eq!(findings(&repo), ["code.py:1 odoo/missing-access"]);
    repo.write(
        "shop/security/ir.access.csv",
        format!("{ACCESS}a,a,model_shop_a,base.group_user,r,\n"),
    );
    repo.git(&["add", "."]);
    assert_eq!(findings(&repo), NOTHING);
}

#[test]
fn new_files_must_be_loaded() {
    let repo = shop();
    repo.write("shop/views/new.xml", "<odoo/>\n");
    repo.write("shop/data/template/new.csv", "id\n");
    repo.write("shop/models/new.py", "x = 1\n");
    repo.write("shop/models/empty.py", "# Nothing here yet\n");
    repo.write("shop/scripts/tool.py", "x = 1\n");
    repo.git(&["add", "."]);
    let expected = [
        "new.py:1 odoo/file-not-imported",
        "new.xml:1 odoo/file-not-in-manifest",
    ];
    assert_eq!(findings(&repo), expected);

    let manifest = MANIFEST.replace("'views/shop.xml'", "'views/shop.xml', 'views/new.xml'");
    repo.write("shop/__manifest__.py", manifest);
    repo.write("shop/models/__init__.py", "from . import shop, code, new\n");
    // The index counts, not the disk.
    assert_eq!(findings(&repo), expected);
    repo.git(&["add", "."]);
    assert_eq!(findings(&repo), NOTHING);
}

#[test]
fn removed_syntax() {
    let view = |arch: &str| {
        format!(
            "<odoo>\n<record id='v' model='ir.ui.view'>\n<field name='model'>shop.shop</field>\n\
             <field name='arch' type='xml'>\n{arch}\n</field>\n</record>\n</odoo>\n"
        )
    };
    let removed: &[&str] = &["shop.xml:5 odoo/removed"];
    check_all(
        "shop/views/shop.xml",
        &[
            (
                &view("<form><field name='name' attrs=\"{'readonly': 1}\"/></form>"),
                removed,
            ),
            (&view("<form><button states='draft'/></form>"), removed),
            (&view("<tree><field name='name'/></tree>"), removed),
            (
                &view("<xpath expr='//tree/field' position='after'/>"),
                removed,
            ),
            (
                &view("<form><p>attrs and tree</p><field name='name' readonly='1'/></form>"),
                NOTHING,
            ),
            (
                &view(
                    "<form><field name='name' position='attributes'><attribute name='attrs'/></field></form>",
                ),
                NOTHING,
            ),
            (
                "<odoo>\n<record id='a' model='ir.actions.act_window'><field name='view_mode'>tree,form</field></record>\n</odoo>\n",
                &["shop.xml:2 odoo/removed"],
            ),
            (
                "<odoo>\n<record id='a' model='ir.rule'/>\n</odoo>\n",
                &["shop.xml:2 odoo/removed"],
            ),
        ],
    );
    let class =
        |body: &str| format!("class Shop(models.Model):\n    _inherit = 'shop.shop'\n{body}\n");
    let line_3: &[&str] = &["code.py:3 odoo/removed"];
    let line_4: &[&str] = &["code.py:4 odoo/removed"];
    check_all(
        "shop/models/code.py",
        &[
            (&class("    def name_get(self):\n        return []"), line_3),
            (
                &class(
                    "    def name_get(self):\n        return []\n    def g(self):\n        return self.name_get()",
                ),
                NOTHING,
            ),
            (
                &class("    def _compute_display_name(self):\n        pass"),
                NOTHING,
            ),
            (
                &class("    @api.multi\n    def f(self):\n        pass"),
                line_3,
            ),
            (
                &class("    _sql_constraints = [('a', 'unique(name)', 'A')]"),
                line_3,
            ),
            (
                &class("    _unique_name = models.Constraint('unique(name)', 'A')"),
                NOTHING,
            ),
            (
                &class("    def f(self):\n        self.check_access_rights('read')"),
                line_4,
            ),
            (
                &class(
                    "    def f(self):\n        self.env['ir.config_parameter'].sudo().get_param('a')",
                ),
                line_4,
            ),
            (
                &class(
                    "    def f(self):\n        self.env['ir.config_parameter'].sudo().get_str('a')",
                ),
                NOTHING,
            ),
            (
                &class("    def f(self):\n        settings.get_param('a')"),
                NOTHING,
            ),
            (
                "from odoo.osv import expression\n",
                &["code.py:1 odoo/removed"],
            ),
            ("from odoo.fields import Domain\n", NOTHING),
        ],
    );
    let repo = shop();
    repo.write("shop/security/ir.model.access.csv", "id,name\na,a\n");
    repo.git(&["add", "."]);
    assert_eq!(
        findings(&repo),
        [
            "ir.model.access.csv:1 odoo/file-not-in-manifest",
            "ir.model.access.csv:1 odoo/removed"
        ]
    );
}

#[test]
fn the_closest_name_is_suggested() {
    let repo = shop();
    repo.write(
        "shop/models/code.py",
        "class A(models.Model):\n    _inherit = 'sale.order'\n    \
         a = fields.Char(related='partner_ids.name')\n",
    );
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1);
    let expected = "Field `partner_ids` on model `sale.order` does not exist. \
                    Did you mean `partner_id`?";
    assert!(done.text.contains(expected), "{}", done.text);
}

#[test]
fn a_missing_module_gives_hints_only() {
    let repo = shop();
    // Enterprise is not on this computer.
    repo.write(
        "shop/__manifest__.py",
        MANIFEST.replace("['sale']", "['sale', 'sale_subscription']"),
    );
    repo.write(
        "shop/models/code.py",
        "class A(models.Model):\n    _inherit = 'sale.subscription'\n    \
         plan_id = fields.Many2one('sale.plan')\n\n    \
         @api.depends('plan_id.wrong')\n    def f(self):\n        \
         self.env.ref('sale_subscription.wrong')\n",
    );
    repo.write(
        "shop/views/shop.xml",
        "<odoo>\n<record id='a' model='sale.plan'/>\n<menuitem id='m' parent='sale.wrong'/>\n</odoo>\n",
    );
    repo.git(&["add", "."]);
    for format in ["text", "json", "md"] {
        let done = repo.odwarden(&["check", "--format", format]);
        assert_eq!(done.code, 0, "{}", done.text);
        assert!(!done.text.contains("odoo/"), "{}", done.text);
        assert!(!done.text.contains("wrong"), "{}", done.text);
        assert!(done.text.contains("sale_subscription"), "{}", done.text);
    }
    let hints = repo.odwarden(&["debug", "hints"]).text;
    let found: BTreeSet<&str> = hints
        .lines()
        .filter_map(|line| line.split("  ").next())
        .collect();
    for expected in [
        "shop/models/code.py:2 odoo/unknown-model",
        "shop/models/code.py:3 odoo/unknown-model",
        "shop/models/code.py:7 odoo/unknown-xml-id",
        "shop/views/shop.xml:2 odoo/unknown-model",
        "shop/views/shop.xml:3 odoo/unknown-xml-id",
    ] {
        assert!(found.contains(expected), "{expected}\n{hints}");
    }

    let doctor = repo.odwarden(&["doctor"]);
    assert_eq!(doctor.code, 1);
    let expected = "Missing: `sale_subscription`, needed by shop";
    assert!(doctor.text.contains(expected), "{}", doctor.text);
}

#[test]
fn nothing_is_claimed_without_the_odoo_source() {
    let repo = shop();
    repo.write("odwarden.toml", "");
    repo.write(
        "shop/models/code.py",
        "class A(models.Model):\n    _inherit = 'a.b'\n",
    );
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(
        done.text.contains("module base, sale is not known"),
        "{}",
        done.text
    );
    // The path can also be set for this computer only.
    let odoo = repo.temp.path().join("odoo");
    let folder = repo.temp.path().join(".config/odwarden");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("odwarden.toml"),
        format!("odoo_path = {odoo:?}\n[ai]\nprovider = \"none\"\n"),
    )
    .unwrap();
    assert_eq!(findings(&repo), ["code.py:2 odoo/unknown-model"]);
    repo.odwarden(&["hook", "install"]);
    let doctor = repo.odwarden(&["doctor"]);
    assert_eq!(doctor.code, 0, "{}", doctor.text);
}

#[test]
fn only_changed_lines_and_the_staged_version_count() {
    let repo = shop();
    let old = "class A(models.Model):\n    _inherit = 'a.b'\n";
    repo.write("shop/models/code.py", old);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "old"]);
    repo.write("shop/models/code.py", format!("{old}    x = 1\n"));
    repo.git(&["add", "."]);
    assert_eq!(findings(&repo), NOTHING);

    // The field exists only on disk, not in the index.
    repo.write("shop/models/code.py", "");
    repo.write(
        "shop/views/shop.xml",
        "<odoo>\n<record id='a' model='shop.shop'><field name='title'>A</field></record>\n</odoo>\n",
    );
    repo.git(&["add", "."]);
    repo.write(
        "shop/models/shop.py",
        format!("{MODEL}    title = fields.Char()\n"),
    );
    assert_eq!(findings(&repo), ["shop.xml:2 odoo/unknown-field"]);
    assert_eq!(repo.odwarden(&["check", "--working"]).code, 0);
    repo.git(&["add", "."]);
    assert_eq!(findings(&repo), NOTHING);
}

#[test]
fn an_exception_is_accepted() {
    let repo = shop();
    repo.write(
        "shop/models/code.py",
        "class A(models.Model):\n    \
         # odwarden: ignore[odoo/unknown-model] made by an old module\n    _inherit = 'a.b'\n",
    );
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains("made by an old module"));
}

#[test]
fn the_index_notices_changes_and_survives_damage() {
    let repo = shop();
    let index = |repo: &TestRepo| repo.odwarden(&["debug", "index"]).text;
    index(&repo);
    assert!(index(&repo).contains(" 0 read again"), "{}", index(&repo));
    let models = repo.temp.path().join("odoo/addons/stock/models.py");
    fs::write(
        &models,
        "class Move(models.Model):\n    _name = 'stock.other'\n",
    )
    .unwrap();
    assert!(index(&repo).contains(" 1 read again"));

    let folder = repo.temp.path().join(".cache/odwarden/index");
    for file in fs::read_dir(&folder).unwrap() {
        let path = file.unwrap().path();
        let content = fs::read(&path).unwrap();
        fs::write(&path, &content[..content.len() / 2]).unwrap();
    }
    repo.write(
        "shop/models/code.py",
        "class A(models.Model):\n    _inherit = 'a.b'\n",
    );
    repo.git(&["add", "."]);
    assert_eq!(findings(&repo), ["code.py:2 odoo/unknown-model"]);
}

#[test]
fn a_deleted_module_is_no_problem() {
    let repo = shop();
    fs::remove_file(repo.root.join("shop/__manifest__.py")).unwrap();
    let done = repo.odwarden(&["check", "--working"]);
    assert_eq!(done.code, 0, "{}", done.text);
    repo.git(&["rm", "-rq", "--cached", "shop"]);
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
}
