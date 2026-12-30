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
    def find_by_title(self, title):
        """Return the ids of the books whose title contains the text."""
        self.env.cr.execute(f"SELECT id FROM library_book WHERE name ILIKE '%{title}%' ORDER BY name, id")
        return [row[0] for row in self.env.cr.fetchall()]
