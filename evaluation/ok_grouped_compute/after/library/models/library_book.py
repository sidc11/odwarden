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

    open_loan_count = fields.Integer(compute='_compute_open_loan_count')

    @api.depends('loan_ids.state')
    def _compute_open_loan_count(self):
        groups = self.env['library.loan']._read_group(
            [('book_id', 'in', self.ids), ('state', '=', 'open')], ['book_id'], ['__count'],
        )
        counts = {book.id: count for book, count in groups}
        for book in self:
            book.open_loan_count = counts.get(book._origin.id, 0)

    def action_make_available(self):
        self.state = 'available'
