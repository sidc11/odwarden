# syntax/python
Python cannot read this file at all. Odoo loads every Python file of a module when it starts, so one broken line stops the whole module.
Risk: Odoo does not start with this module, or the installation stops with a SyntaxError.
Bad:
    def total(self:
        return 1
Good:
    def total(self):
        return 1

# syntax/xml
This XML file is not well formed: a tag is not closed, or a special character such as `&` or `<` is written directly in a text.
Risk: the installation or update of the module stops, and none of the views in the file are loaded.
Bad:
    <field name="name">Rent & Return</field>
Good:
    <field name="name">Rent &amp; Return</field>

# git/merge-marker
Git writes these markers into a file when two people changed the same lines. Somebody must choose the right version and delete the markers.
Risk: the file is broken or holds both versions of the code, so one of the two changes can get lost.
Bad:
    <<<<<<< HEAD
    price = 10
    =======
    price = 12
    >>>>>>> feature
Good:
    price = 12

# security/exposed-secret
A real password, key or token is written in the code. Everybody who can read the repository can use it, and Git keeps it in the history also after you delete the line.
Risk: somebody else logs in to the service with it. If it was ever pushed, replace it with a new one at the service.
Bad:
    API_KEY = "the real key"
Good:
    api_key = self.env['ir.config_parameter'].sudo().get_param('my_module.api_key')

# correctness/debugger
This line stops the program and waits for a developer. It is useful while you search for a mistake, but must not stay in the code.
Risk: on a server nobody answers, so the request of the user hangs until it is stopped.
Bad:
    breakpoint()
    order.action_confirm()
Good:
    order.action_confirm()

# template/t-raw
`t-raw` does not exist any more in Odoo 20. `t-out` replaces it, and it makes special characters in a text harmless.
Risk: the value is not shown. In old versions a user could also use it to run a script in the browser of somebody else.
Bad:
    <span t-raw="record.name"/>
Good:
    <span t-out="record.name"/>

# odoo/unknown-model
No module that this one needs defines a model with this name. It is often a typing mistake, an old name, or a name that an AI made up.
Risk: the installation stops, or the code fails with a KeyError when a user gets to this line.
Bad:
    partners = self.env['res.partners'].search([])
Good:
    partners = self.env['res.partner'].search([])

# odoo/unknown-field
The model has no field with this name, also not in the modules that this one needs.
Risk: the view cannot be installed, or the code fails when a user gets to this line.
Bad:
    <field name="partner_ids"/>  on sale.order
Good:
    <field name="partner_id"/>  on sale.order

# odoo/unknown-xml-id
No module defines a record with this XML id, so the reference points to nothing.
Risk: the installation stops with "External ID not found", or `env.ref` fails when a user gets to this line.
Bad:
    <menuitem id="menu_books" action="book_acton"/>
Good:
    <menuitem id="menu_books" action="book_action"/>

# odoo/missing-depends
The name exists, but in a module that is missing from `depends` in `__manifest__.py`. It works on your computer because that module happens to be installed there.
Risk: the installation fails in a database without that module, or when Odoo loads the modules in another order.
Bad:
    'depends': ['base'],            # but the code uses sale.order
Good:
    'depends': ['sale'],

# odoo/missing-access
Odoo refuses access to a model until a rule allows it. This new model has a menu or an action, but no such rule.
Risk: every user except the administrator gets an access error when opening it.
Bad:
    # no line for library.book in security/ir.access.csv
Good:
    id,name,model_id,group_id/id,operation,domain
    access_library_book,library.book,library.book,base.group_user,crud,

# odoo/file-not-in-manifest
Odoo only loads XML and CSV files that are listed in `__manifest__.py`. This file is not listed.
Risk: nothing in the file exists in the database, and there is no error that tells you.
Bad:
    'data': [],
Good:
    'data': ['views/library_book_views.xml'],

# odoo/file-not-imported
Python only loads a file that an `__init__.py` imports. Nothing imports this one.
Risk: the models and methods in the file do not exist, and there is no error that tells you.
Bad:
    # models/__init__.py is empty
Good:
    # models/__init__.py
    from . import library_book

# odoo/removed
This was correct in an older version of Odoo, but Odoo 20 does not know it any more. Many examples on the internet, and AI tools, still use the old form.
Risk: the installation stops, or Odoo ignores the line without telling you.
Bad:
    <tree><field name="name" attrs="{'invisible': [('state', '=', 'draft')]}"/></tree>
Good:
    <list><field name="name" invisible="state == 'draft'"/></list>

# stable/method-signature
Modules that you do not know can override or call a public method. A released version must keep its name and its parameters. This rule is only checked with `stable_policy = true`.
Risk: after an update, a module of a customer stops with an error.
Bad:
    def confirm(self, notify):  # was: def confirm(self)
Good:
    def confirm(self):
        notify = self.env.context.get("notify")

# stable/data-model
A server gets a new version of the code first, and many never update the database. New models, new stored fields and other types need that update. This rule is only checked with `stable_policy = true`.
Risk: every page that uses the model fails, because PostgreSQL does not have the column.
Bad:
    is_urgent = fields.Boolean()  # new in a released version
Good:
    is_urgent = fields.Boolean(compute="_compute_is_urgent")

# stable/removed-xml-id
Databases and other modules refer to records by their XML id. A released version must keep it. This rule is only checked with `stable_policy = true`.
Risk: a module that inherits the view can no longer be installed or updated.
Bad:
    <!-- the record view_order_form is deleted -->
Good:
    <record id="view_order_form" model="ir.ui.view">

# stable/translation-template
The terms for translators are exported by Odoo itself. A fix for a released version must not change `.pot` files. This rule is only checked with `stable_policy = true`.
Risk: the next export overwrites the change, and merging becomes difficult.
Bad:
    git add shop/i18n/shop.pot
Good:
    git restore --staged shop/i18n/shop.pot

# odoo-security/access-control
Access rules decide who can read, create, change and delete records. Something here gives more people, or more operations, than needed.
Risk: a portal user or a visitor reads or changes data of other people.
Bad:
    access_book_all,all,library.book,base.group_portal,crud,
Good:
    access_book_portal,portal,library.book,base.group_portal,r,"[('partner_id', '=', user.partner_id.id)]"

# odoo-security/field-level-access
Hiding a field in a view does not protect it: a user can still read it with a direct request. `groups` on the field itself protects it. A `related` field reads with full rights, so it can show data that the user may not see.
Risk: every user with access to the model can read a password, a token or a private value.
Bad:
    api_token = fields.Char()
Good:
    api_token = fields.Char(groups='base.group_system')

# odoo-security/default-to-private-methods
Every method without `_` at the start can be called by every logged-in user from outside, with any values and any records.
Risk: somebody calls the method directly and skips the button, the view and the checks around it.
Bad:
    def set_paid(self):
        self.sudo().state = 'paid'
Good:
    def _set_paid(self):
        self.sudo().state = 'paid'

# odoo-security/use-the-orm-parameterize-sql
A value was put into the text of an SQL query. The database cannot tell the value and the command apart. Use the ORM, or pass the value separately.
Risk: a user types SQL in a field, and so reads, changes or deletes any data (SQL injection).
Bad:
    self.env.cr.execute("SELECT id FROM library_book WHERE name = '%s'" % name)
Good:
    self.env['library.book'].search([('name', '=', name)])

# odoo-security/domain-injection
A search condition from a user was joined to a condition that protects the data, as lists. A user list that starts with '|' changes the meaning of the whole condition.
Risk: the protection becomes "this or anything", and the user sees all records.
Bad:
    domain = user_domain + [('user_id', '=', self.env.uid)]
Good:
    domain = Domain(user_domain) & Domain('user_id', '=', self.env.uid)

# odoo-security/dont-over-sudo
`sudo()` switches off all access rules. That is dangerous when a user decides which record or which values are used.
Risk: a normal or portal user reads or changes records that the rules do not allow.
Bad:
    record.sudo().write(post)
Good:
    record.check_access('write')
    record.write({key: post[key] for key in ('name', 'email') if key in post})

# odoo-security/routes-auth-post-csrf
A web address must say who may open it, and one that changes data must only accept POST with a security token.
Risk: a visitor gets internal data, or another website makes the browser of a logged-in user change data without asking (CSRF).
Bad:
    @http.route('/book/delete', auth='public')
Good:
    @http.route('/book/delete', type='http', auth='user', methods=['POST'])

# odoo-security/prevent-xss-escape-on-the-way-into-the-dom
Text from a user is put into a page as HTML, so the browser runs what is in it.
Risk: somebody saves a script as a name or a comment. It then runs with the rights of everybody who opens the page (XSS).
Bad:
    Markup(f"<p>{name}</p>")
Good:
    Markup("<p>%s</p>") % name

# odoo-security/open-files-with-file_open-not-open
`open()` opens any file of the server. `file_open()` only opens files in the folders of Odoo.
Risk: a user who can influence the path reads the settings with passwords, or overwrites a file.
Bad:
    with open(path) as file:
Good:
    from odoo.tools import file_open
    with file_open('library/data/books.json') as file:

# odoo-security/eval-is-evil
`eval` and `exec` run a text as a program. Use a function that can only read data.
Risk: whoever can influence the text runs any command on the server.
Bad:
    values = eval(text)
Good:
    values = json.loads(text)

# odoo-security/dont-return-complex-objects-from-model-methods
A method of a model gives back a technical object, such as a key or a connection. Code in server actions can call it and use everything inside the object.
Risk: a user who may write server actions reads files or runs programs on the server.
Bad:
    def get_key(self):
        return load_private_key(self.key)
Good:
    def _sign(self, data):
        return load_private_key(self.key).sign(data)    # gives back bytes only

# odoo-security/getattrsetattr-are-not-your-friends
`getattr` with a name from outside gives access to everything inside the object, not only to fields.
Risk: somebody asks for an internal name and gets from there to running code on the server.
Bad:
    value = getattr(record, field_name)
Good:
    if field_name in ('name', 'email'):
        value = record[field_name]

# odoo-security/never-pickle
Data in the `pickle` format can contain a program that runs when the data is loaded.
Risk: whoever can change the data runs any code on the server.
Bad:
    data = pickle.loads(content)
Good:
    data = json.loads(content)

# odoo-security/timing-attacks
`==` stops at the first wrong character, so a comparison takes longer when more characters are right. `consteq` always takes the same time.
Risk: with many attempts somebody can guess a secret token character by character.
Bad:
    if token == record.access_token:
Good:
    if consteq(token, record.access_token):

# odoo-security/mutable-default-arguments
Python creates a default list or dictionary only once, and every call uses the same one.
Risk: values of one user or call appear in the next one.
Bad:
    def _prepare(self, values=[]):
Good:
    def _prepare(self, values=None):
        values = list(values or [])

# odoo-guidelines/security/access-rights
In Odoo 20 all access rules are in `security/ir.access.csv`. A row with a group allows something. A row without a group limits everybody and never allows anything.
Risk: users cannot open the model, or see records of a company or a person that they should not see.
Bad:
    access_book,book,library.book,base.group_everyone,crud,
Good:
    access_book,book,library.book,base.group_user,crud,
    company_book,book company,library.book,,crud,"[('company_id', 'in', company_ids)]"

# odoo-guidelines/performance/batch-orm-calls
The code asks the database once for every record in a loop. One question for all records together is much faster.
Risk: it is fast with ten test records and takes minutes with ten thousand real ones.
Bad:
    for values in values_list:
        self.env['library.book'].create(values)
Good:
    self.env['library.book'].create(values_list)

# odoo-guidelines/performance/use-search_fetch-when-the-domain-and-the-rules-are-simple
`search` only finds the records, and reading a field then needs a second question. `search_fetch` does both at once.
Risk: twice as many questions to the database as needed.
Bad:
    titles = self.env['library.book'].search(domain).mapped('name')
Good:
    titles = self.env['library.book'].search_fetch(domain, ['name']).mapped('name')

# odoo-guidelines/performance/do-not-read-an-x2many-that-grows-without-bound
Reading a list of linked records loads all of them. Lists such as messages or loans become longer every year.
Risk: the page is fast today and slow in an old database.
Bad:
    if len(book.loan_ids) > 25:
Good:
    if self.env['library.loan'].search_count([('book_id', '=', book.id)], limit=26) > 25:

# odoo-guidelines/performance/performance-conventions
The database is faster at choosing and finding records than Python. Let it do that, and use a set or a dictionary for lookups in Python.
Risk: Odoo loads far more records than needed, and becomes slow with real data.
Bad:
    books = Book.search([]).filtered(lambda book: book.state == 'free')
Good:
    books = Book.search([('state', '=', 'free')])

# odoo-guidelines/orm/recordsets-domains-and-context
Odoo works with sets of records. A set can hold no record, one or many, and the code must be right for each case.
Risk: an error such as "Expected singleton" when a user selects several records, or a comparison that is true by accident.
Bad:
    def action_open(self):
        return self.name.upper()
Good:
    def action_open(self):
        self.ensure_one()
        return self.name.upper()

# odoo-guidelines/orm/computes-onchange-and-constraints
A computed field is only updated when a field in `@api.depends` changes. `@api.onchange` only runs in the form, not for imports or other code.
Risk: the field keeps an old value, or wrong data is saved because the check never ran.
Bad:
    @api.depends('price')
    def _compute_total(self):
        for line in self:
            line.total = line.price * line.quantity
Good:
    @api.depends('price', 'quantity')
    def _compute_total(self):
        for line in self:
            line.total = line.price * line.quantity

# odoo-guidelines/orm/end-_order-on-a-unique-field
When two records have the same value in the sort field, the database can give them in any order. A unique field at the end decides.
Risk: a record appears on two pages of a list and another one on none.
Bad:
    _order = 'sequence'
Good:
    _order = 'sequence, id'

# odoo-guidelines/orm/methods-and-extension-points
Methods start with `_` unless they must be called from outside. A model must also work without a web request, for example in a scheduled action.
Risk: users can call internal methods directly, or the code fails outside the browser.
Bad:
    def compute_fee(self):
        return request.params['fee']
Good:
    def _get_fee(self, fee):
        return fee

# odoo-guidelines/orm/set-a-state-never-flip-it
A method that changes a value to its opposite depends on what the value was before. A method that sets a fixed value always gives the same result.
Risk: after a double click the second call undoes the first one.
Bad:
    book.is_published = not book.is_published
Good:
    def action_publish(self):
        self.is_published = True

# odoo-guidelines/orm/transactions-and-exceptions
Odoo saves everything at the end of a request, or nothing when there is an error. `commit()` and a caught error without a savepoint break this.
Risk: half of the work is saved, such as an invoice without its lines.
Bad:
    try:
        self._create_invoice()
    except Exception:
        pass
Good:
    try:
        with self.env.cr.savepoint():
            self._create_invoice()
    except UserError as error:
        _logger.warning("No invoice: %s", error)

# odoo-guidelines/orm/raw-sql-flush-invalidate-recompute
Odoo keeps changes in memory for a while. A direct SQL query does not see these, and Odoo does not notice what the query changes.
Risk: the query reads old values, or its result is overwritten or not shown.
Bad:
    self.env.cr.execute("UPDATE library_book SET sequence = 1")
Good:
    self.env['library.book'].search([]).write({'sequence': 1})

# odoo-guidelines/overrides/call-super-in-an-override-change-only-what-differs
Several modules can extend the same method. `super()` calls the others. Without it their code never runs.
Risk: a function of another module stops working, without any error.
Bad:
    def write(self, vals):
        return True
Good:
    def write(self, vals):
        result = super().write(vals)
        self._update_shelf()
        return result

# odoo-guidelines/overrides/put-what-every-path-needs-in-create-write-or-apiondelete
Records are also created, changed and deleted by imports and by other modules, not only by your button. What must always happen belongs in `create`, `write` or an `@api.ondelete` method.
Risk: it only happens for people who use that button, and the data is wrong for everybody else.
Bad:
    def action_delete(self):
        self._notify_members()
        self.unlink()
Good:
    @api.ondelete(at_uninstall=False)
    def _unlink_notify_members(self):
        self._notify_members()

# odoo-guidelines/python/imports
Imports are in four groups: Python itself, other libraries, `odoo`, and `odoo.addons`.
Risk: an import that is missing or in the wrong place can stop the module from loading.
Bad:
    from odoo import models
    import json
Good:
    import json

    from odoo import models

# odoo-guidelines/python/naming-and-model-layout
Odoo and its developers expect fixed names, such as `_compute_<field>`, and singular names for models.
Risk: other developers misread the code, or two things get the same name and one replaces the other.
Bad:
    _name = 'library.books'
Good:
    _name = 'library.book'

# odoo-guidelines/python/translate-only-static-literals
Odoo finds a translation by the exact text in the code. A text that is put together before the lookup has no translation.
Risk: users see the message in English, whatever their language is.
Bad:
    raise UserError(self.env._("Book %s is lent" % book.name))
Good:
    raise UserError(self.env._("Book %s is lent", book.name))

# odoo-guidelines/fields/fields
The definition of a field decides how it is stored, found and protected. Something here does not fit how the field is used.
Risk: slow searches, wrong values, or data that the wrong people can read.
Bad:
    barcode = fields.Char()              # searched all the time
Good:
    barcode = fields.Char(index=True)

# odoo-guidelines/architecture/put-code-in-the-module-that-owns-its-concern
Each part of a function belongs in the module that is about it. Code that connects two apps belongs in a small module between them.
Risk: customers must install an app that they do not need, or the function is missing where it is needed.
Bad:
    library/models/sms_notify.py         # other apps need it too
Good:
    sms_notify/models/sms_notify.py      # library only depends on it

# odoo-review/code-the-diff-never-shows
The change is correct by itself, but other code that depends on it was not changed with it.
Risk: something fails in a place that nobody looked at, such as a view that still uses the old name.
Bad:
    due_date = fields.Date()             # was `date_due`, the view still uses it
Good:
    # rename the field in the views, the reports and the existing data too

# odoo-review/merits-checks
The change does what it says in the usual case, but not in every case, such as an empty value, several records or a second run.
Risk: users get an error or a wrong result in the case that was not thought of.
Bad:
    for book in self:
        if not book.loan_ids:
            return                       # skips all other books too
Good:
    for book in self:
        if not book.loan_ids:
            continue

# odoo-guidelines/tests/tests
Odoo only runs a test when its file is named `test_*.py` and is imported in `tests/__init__.py`.
Risk: the test never runs, so everybody thinks that the code is tested.
Bad:
    tests/library.py
Good:
    tests/test_library.py                # with `from . import test_library`

# odoo-guidelines/tests/freeze-the-cursor-time-with-mock_datetime_and_now
There are two clocks in a test: that of Python and that of the database. `freeze_time` only stops the first one.
Risk: the test fails on some days, for example around midnight.
Bad:
    with freeze_time("2024-01-01"):
Good:
    with self.mock_datetime_and_now("2024-01-01"):

# odoo-guidelines/tests/check-a-json-rpc-call-by-its-result-never-by-its-status
Such a call answers with status 200 also when it fails. The error is in the content of the answer.
Risk: the test passes although the function is broken.
Bad:
    self.assertEqual(self.url_open(url, json=data).status_code, 200)
Good:
    result = self.make_jsonrpc_request(url, data)

# odoo-guidelines/tests/run-the-postcommit-hooks-a-test-depends-on
Some work, such as a notification, only happens after the data is saved for good. A test never does that by itself.
Risk: the test does not check that work at all.
Bad:
    book.action_lend()
Good:
    with self.registry_test_mode(), self.registry.cursor() as cr:
        self.env(cr=cr)['library.book'].browse(book.id).action_lend()

# odoo-guidelines/tests/clear-the-cache-before-acting-as-a-restricted-user
Odoo gives a value that is already in memory without checking the access rules. In a test, the preparation has already loaded it.
Risk: the test passes, but real users get an access error.
Bad:
    book.with_user(self.reader).action_lend()
Good:
    self.env.invalidate_all()
    book.with_user(self.reader).action_lend()

# odoo-guidelines/tests/assert-only-on-the-records-the-test-created
The database of a test can already hold records, such as example data. A test must only look at its own.
Risk: the test fails as soon as another module or the example data is installed.
Bad:
    self.assertEqual(Book.search_count([]), 1)
Good:
    before = Book.search_count([])
    Book.create({'name': 'Dune Test Edition'})
    self.assertEqual(Book.search_count([]), before + 1)

# odoo-guidelines/xml/views-actions-and-data-records
Views, menus and other records in XML follow fixed forms. Something here does not do what it seems to do.
Risk: an update of the module does not change the record, or overwrites what the customer changed.
Bad:
    <template id="page" active="False">  # ignored when the module is updated
Good:
    <record id="page" model="ir.ui.view"><field name="active" eval="False"/></record>

# odoo-guidelines/xml/anchor-view-inheritance-on-names-never-on-position
The change to a view looks for "the second group, the third field". That is another place as soon as somebody adds a field.
Risk: after an update the field is in the wrong place, or the module cannot be installed.
Bad:
    <xpath expr="//group[2]/field[3]" position="after">
Good:
    <field name="partner_id" position="after">

# odoo-guidelines/manifest/manifest
`__manifest__.py` tells Odoo what the module needs and which files to load, and in which order.
Risk: the installation fails in a new database, or files are not loaded.
Bad:
    'data': ['views/menu.xml', 'views/book_views.xml'],    # the menu needs the action
Good:
    'data': ['views/book_views.xml', 'views/menu.xml'],

# odoo-guidelines/module_structure/module-structure-and-file-naming
Odoo modules have fixed folders and file names, so that everybody finds things in the same place.
Risk: people miss the code, or Odoo does not load it.
Bad:
    library/python/stuff.py
Good:
    library/models/library_book.py

# odoo-guidelines/controllers/controllers
A controller answers web addresses. It must say who may open them, and a changed controller must keep `@route`.
Risk: a visitor gets internal data, or the address does not work as intended.
Bad:
    @route('/books/all', auth='public')      # shows internal data
Good:
    @route('/books/all', auth='user')

# odoo-guidelines/reports/qweb-pdf-reports
A report with its own `_get_report_values` must give the template everything that it uses. `t-lang` only works together with `t-call`.
Risk: the PDF is empty, cannot be printed, or is in the wrong language.
Bad:
    <div t-lang="partner.lang">
Good:
    <t t-call="library.report_book" t-lang="partner.lang"/>

# odoo-web-guidelines/javascript/organize-files-by-feature-not-by-type
All files of one function belong in one folder: the component, its template and its styles.
Risk: people change one part and miss the others.
Bad:
    static/src/components/notification.js
Good:
    static/src/notification/notification.js

# odoo-web-guidelines/javascript/end-a-sort-comparator-on-a-unique-key
A function for sorting must give a clear answer for every pair, also when two items have the same name.
Risk: the rows change places by themselves, or are sorted differently in another browser.
Bad:
    books.sort((a, b) => (a.title > b.title ? 1 : -1));
Good:
    books.sort((a, b) => a.title.localeCompare(b.title) || a.id - b.id);

# odoo-web-guidelines/javascript/batch-rpcs
Every request to the server takes time and is saved separately. One request for all records is faster and safer.
Risk: the page is slow, and when the second request fails, the first one is already saved.
Bad:
    for (const id of ids) { await orm.write("library.book", [id], values); }
Good:
    await orm.write("library.book", ids, values);

# odoo-web-guidelines/javascript/avoid-getters
A getter looks like a simple value but runs code every time.
Risk: slow code that nobody notices when reading it.
Bad:
    get total() { return this.lines.reduce(sum, 0); }
Good:
    computeTotal() { return this.lines.reduce(sum, 0); }

# odoo-web-guidelines/javascript/avoid-patching-javascript-code
A patch changes code of another module from outside. Whoever reads that code cannot see it.
Risk: after an update of the other module the patch no longer fits, and both stop working.
Bad:
    patch(ListRenderer.prototype, { onClick() { ... } });
Good:
    // use a place that is made for extensions, such as a registry or a subclass

# odoo-web-guidelines/javascript/use-window-members-directly-not-the-browser-object
The `browser` object was only needed for old tests and is no longer recommended. `location` is the one exception.
Risk: the code has to be changed when `browser` is removed.
Bad:
    browser.setTimeout(callback, 100);
Good:
    setTimeout(callback, 100);

# odoo-web-guidelines/javascript/use-the-owl-3-hooks-not-the-owl-2-compatibility-ones
Odoo 20 uses Owl 3. The old functions still work for now, but they will be removed.
Risk: the code stops working in a later version.
Bad:
    useLayoutEffect((open) => open && this.load(), () => [this.state.open]);
Good:
    useOnChange(() => [this.state.open], (open) => open && this.load());

# odoo-web-guidelines/javascript/order-concurrent-calls-with-the-concurrency-helpers
When a new request starts before the last one is finished, the answers can come back in the wrong order.
Risk: the page shows the result of an old search, or two saves mix.
Bad:
    this.results = await this.search(text);
Good:
    this.results = await this.keepLast.add(this.search(text));

# odoo-web-guidelines/tests/pair-every-absence-check-with-a-positive-one
A test that something is not on the page also passes when nothing has happened yet, or when the name is misspelled.
Risk: the test can never fail, so it proves nothing.
Bad:
    expect(".o_error").toHaveCount(0);
Good:
    await waitFor(".o_message");
    await animationFrame();
    expect(".o_error").toHaveCount(0);

# odoo-web-guidelines/tests/freeze-the-time-when-a-test-meets-a-timer
Some code waits a moment before it does something. A test must control that moment and not depend on the speed of the computer.
Risk: the test sometimes fails on a slow computer.
Bad:
    await contains("input").edit("Dune", { confirm: false });
    expect.verifySteps([]);
Good:
    freezeTime();
    await contains("input").edit("Dune", { confirm: false });
    await advanceTime(250);
    expect.verifySteps(["search_books"]);

# odoo-web-guidelines/templates/give-every-icon-roleimg-and-a-label-or-aria-hidden
A program that reads the page aloud for blind people reads the technical name of an icon, unless you hide it or give it a label.
Risk: these users hear "open_in_new" and do not know what the button does.
Bad:
    <button><i class="oi" data-icon="delete"/></button>
Good:
    <button aria-label="Delete"><i class="oi" data-icon="delete" role="img" aria-hidden="true"/></button>

# odoo-web-guidelines/scss/scss-and-css
Styles need names with `o_<module>` at the start, so that they do not change other parts of Odoo.
Risk: the look of another page changes too.
Bad:
    .title { color: red; }
Good:
    .o_library_title { color: red; }

# odoo-web-guidelines/assets/assets
Pictures, fonts and libraries belong in the module. A link to another website is not under your control.
Risk: the page breaks when that website is offline or changes the file.
Bad:
    <img src="https://example.com/logo.png"/>
Good:
    <img src="/library/static/img/logo.png"/>
