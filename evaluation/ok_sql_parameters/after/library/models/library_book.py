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

    @api.model
    def _get_price_median(self, author):
        """Return the median price of the books of an author, which the ORM cannot compute."""
        query = self._search([('author_id', '=', author.id), ('price', '>', 0)])
        price = SQL.identifier(self._table, 'price', to_flush=self._fields['price'])
        rows = self.env.execute_query(query.select(
            SQL("percentile_cont(%s) WITHIN GROUP (ORDER BY %s)", 0.5, price),
        ))
        return rows[0][0] or 0.0
