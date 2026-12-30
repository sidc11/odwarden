from odoo import api, fields, models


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
    def search_catalog(self, domain, limit=20):
        """Used by the search box of the catalog."""
        own = [('company_id', '=', self.env.company.id), ('state', '=', 'available')]
        books = self.sudo().search(domain + own, limit=min(limit, 100))
        return [{'id': book.id, 'name': book.name} for book in books]
