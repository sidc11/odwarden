from odoo import api, fields, models
from odoo.tools import SQL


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

    def _raise_price(self, factor):
        """Raise the prices and return the new total."""
        if not self:
            return 0.0
        self.env.cr.execute(SQL(
            "UPDATE library_book SET price = price * %s WHERE id IN %s", factor, tuple(self.ids),
        ))
        return sum(self.mapped('price'))
