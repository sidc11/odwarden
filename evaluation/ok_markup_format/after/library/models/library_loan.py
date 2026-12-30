from markupsafe import Markup

from odoo import api, fields, models


class LibraryLoan(models.Model):
    _name = 'library.loan'
    _description = "Loan"
    _inherit = ['mail.thread', 'portal.mixin']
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

    def _notify_borrower(self):
        for loan in self:
            loan.message_post(
                body=Markup("<p>%s</p><p>%s</p>") % (
                    self.env._("Your loan is due on %s.", loan.date_due),
                    loan.note or '',
                ),
                partner_ids=loan.borrower_id.ids,
            )
