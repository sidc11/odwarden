from odoo import api, fields, models
from odoo.exceptions import UserError


class LibraryLoan(models.Model):
    _name = 'library.loan'
    _description = "Loan"
    _inherit = ['mail.thread', 'mail.activity.mixin', 'portal.mixin']
    _order = 'date_due desc, id desc'

    book_id = fields.Many2one('library.book', required=True, index=True, ondelete='restrict')
    company_id = fields.Many2one(related='book_id.company_id', store=True, index=True)
    borrower_id = fields.Many2one('res.partner', required=True, index=True)
    date_due = fields.Date(required=True)
    date_returned = fields.Date()
    days = fields.Integer(default=14)
    fee = fields.Float()
    note = fields.Text()
    state = fields.Selection(
        [('open', "Open"), ('returned', "Returned"), ('late', "Late")],
        default='open', required=True, index=True,
    )

    def action_return(self):
        self.write({'state': 'returned', 'date_returned': fields.Date.context_today(self)})

    def action_renew(self, days):
        """Renew the loans, when nobody else waits for the book.

        :param int days: number of days, from 1 to 30
        :return: the loans that could not be renewed
        """
        self.check_access('write')
        if not isinstance(days, int) or not 1 <= days <= 30:
            raise UserError(self.env._("A loan can be renewed for 1 to 30 days."))
        today = fields.Date.context_today(self)
        waiting = self.env['library.loan'].search([
            ('book_id', 'in', self.book_id.ids),
            ('state', '=', 'open'),
            ('id', 'not in', self.ids),
        ]).book_id
        refused = self.filtered(lambda loan: loan.state != 'open' or loan.book_id in waiting)
        renewed = self - refused
        by_date = renewed.grouped('date_due')
        for date_due, loans in by_date.items():
            start = max(date_due, today)
            loans.write({
                'date_due': fields.Date.add(start, days=days),
                'days': days,
            })
        if refused:
            refused.activity_ids.unlink()
        # Library users can only read books.
        renewed.book_id.sudo().write({'last_renewal': today})
        return refused
