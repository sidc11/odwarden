from odoo import api, fields, models
from odoo.fields import Domain


class LibraryBook(models.Model):
    _name = 'library.book'
    _description = "Book"
    _inherit = ['mail.thread']
    _order = 'name, id'

    name = fields.Char(required=True, index='trigram')
    isbn = fields.Char("ISBN", index=True)
    author_id = fields.Many2one('res.partner', index=True)
    company_id = fields.Many2one('res.company', required=True, default=lambda self: self.env.company)
    pages = fields.Integer()
    price = fields.Float()
    state = fields.Selection(
        [('draft', "Draft"), ('available', "Available"), ('lost', "Lost")],
        default='draft', required=True, tracking=True,
    )
    loan_ids = fields.One2many('library.loan', 'book_id')

    def action_make_available(self):
        self.state = 'available'

    @api.model
    def _search_catalog(self, text='', author=None):
        """Used by the search box of the catalog."""
        domain = Domain('state', '=', 'available')
        if text:
            domain &= Domain('name', 'ilike', text) | Domain('isbn', '=', text)
        if author:
            domain &= Domain('author_id', '=', author.id)
        return self.search(domain, limit=80)
